//! URL checks for URL-bearing attributes.
//!
//! Values arrive here after the HTML parser has decoded character references, so an
//! entity-encoded scheme (`&#106;avascript:`) is already plain text. What is left is what
//! the browser's URL parser forgives: it strips leading and trailing C0 controls and spaces
//! and removes every tab and newline anywhere, and compares schemes without regard to case.
//! [`clean_url`] does the same and then insists that anything that reads as a scheme is on
//! the allow-list; a value whose scheme part is not a well-formed scheme is refused rather
//! than guessed at.

use std::collections::BTreeSet;

/// The URL a browser would see in `value`, or `None` if it must not be kept: its scheme is
/// not in `schemes` (lower case), it is malformed, or it is empty.
pub(crate) fn clean_url(value: &str, schemes: &BTreeSet<String>) -> Option<String> {
    let trimmed = value.trim_matches(|c: char| c <= ' ');
    let cleaned: String = trimmed
        .chars()
        .filter(|&c| c != '\t' && c != '\n' && c != '\r')
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let delimiter = cleaned.find([':', '/', '?', '#', '\\']);
    if let Some(at) = delimiter
        && cleaned[at..].starts_with(':')
    {
        let scheme = cleaned[..at].to_ascii_lowercase();
        if !is_scheme(&scheme) || !schemes.contains(&scheme) {
            return None;
        }
        // The scheme is written in lower case so that the output does not depend on how
        // the author capitalised it.
        return Some(format!("{scheme}{}", &cleaned[at..]));
    }
    // No scheme: a relative reference (path, query or fragment). A colon after the first
    // `/`, `?` or `#` is part of the path or query.
    if cleaned.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(cleaned)
}

/// Whether `scheme` is a syntactically valid URL scheme (RFC 3986: a letter, then
/// letters, digits, `+`, `-` or `.`).
fn is_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// A `srcset` value rebuilt from its candidates, or `None` if any candidate's URL or
/// descriptor is unacceptable (the attribute is then dropped whole).
///
/// Follows the WHATWG "parse a srcset attribute" steps: candidates are separated by commas
/// and whitespace; a URL is a run of non-whitespace characters (trailing commas end the
/// candidate); descriptors run to the next comma outside parentheses.
pub(crate) fn clean_srcset(value: &str, schemes: &BTreeSet<String>) -> Option<String> {
    let chars: Vec<char> = value.chars().collect();
    let mut position = 0;
    let mut candidates = Vec::new();
    loop {
        while position < chars.len()
            && (chars[position].is_ascii_whitespace() || chars[position] == ',')
        {
            position += 1;
        }
        if position >= chars.len() {
            break;
        }
        let start = position;
        while position < chars.len() && !chars[position].is_ascii_whitespace() {
            position += 1;
        }
        let mut url: String = chars[start..position].iter().collect();
        let mut descriptors = String::new();
        if url.ends_with(',') {
            url = url.trim_end_matches(',').to_owned();
        } else {
            let mut depth = 0usize;
            while position < chars.len() {
                let c = chars[position];
                if c == '(' {
                    depth += 1;
                } else if c == ')' {
                    depth = depth.saturating_sub(1);
                } else if c == ',' && depth == 0 {
                    position += 1;
                    break;
                }
                descriptors.push(c);
                position += 1;
            }
        }
        let url = clean_url(&url, schemes)?;
        if url.contains(',') {
            // A comma inside the URL would be read as a candidate separator when the
            // attribute is parsed again.
            return None;
        }
        let descriptor = clean_descriptor(descriptors.trim())?;
        candidates.push(if descriptor.is_empty() {
            url
        } else {
            format!("{url} {descriptor}")
        });
    }
    if candidates.is_empty() {
        None
    } else {
        Some(candidates.join(", "))
    }
}

/// A width (`480w`) or density (`2x`, `1.5x`) descriptor, or none.
fn clean_descriptor(descriptor: &str) -> Option<String> {
    if descriptor.is_empty() {
        return Some(String::new());
    }
    let (number, unit) = descriptor.split_at(descriptor.len() - 1);
    let valid = match unit {
        "w" => {
            !number.is_empty() && number.len() <= 5 && number.bytes().all(|b| b.is_ascii_digit())
        }
        "x" => {
            let mut parts = number.splitn(2, '.');
            let whole = parts.next().unwrap_or_default();
            let fraction = parts.next();
            !whole.is_empty()
                && whole.len() <= 2
                && whole.bytes().all(|b| b.is_ascii_digit())
                && fraction.is_none_or(|f| {
                    !f.is_empty() && f.len() <= 3 && f.bytes().all(|b| b.is_ascii_digit())
                })
        }
        _ => false,
    };
    valid.then(|| descriptor.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> BTreeSet<String> {
        ["http", "https", "mailto"]
            .into_iter()
            .map(String::from)
            .collect()
    }

    #[test]
    fn keeps_allowed_and_relative_urls() {
        let s = web();
        assert_eq!(
            clean_url("https://a.test/x", &s).as_deref(),
            Some("https://a.test/x")
        );
        assert_eq!(
            clean_url("HTTPS://a.test", &s).as_deref(),
            Some("https://a.test")
        );
        assert_eq!(
            clean_url("  /path?a=b:c ", &s).as_deref(),
            Some("/path?a=b:c")
        );
        assert_eq!(clean_url("#top", &s).as_deref(), Some("#top"));
        assert_eq!(clean_url("page.html", &s).as_deref(), Some("page.html"));
        assert_eq!(
            clean_url("mailto:a@b.test", &s).as_deref(),
            Some("mailto:a@b.test")
        );
        assert_eq!(
            clean_url("//cdn.test/a", &s).as_deref(),
            Some("//cdn.test/a")
        );
    }

    #[test]
    fn refuses_script_schemes_however_they_are_written() {
        let s = web();
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            " \u{1}javascript:alert(1)",
            "java\tscript:alert(1)",
            "java\nscript:alert(1)",
            "java\rscript:alert(1)",
            "java\u{0}script:alert(1)",
            "vbscript:msgbox(1)",
            "data:text/html,<script>alert(1)</script>",
            "DATA:image/svg+xml;base64,AAAA",
            "\u{ff4a}avascript:alert(1)",
            "javascript\u{3a}alert(1)",
            "file:///etc/passwd",
            "ftp://x",
            "1http:x",
            ":foo",
            "",
            "   ",
            "\u{1}\u{2}",
            "a\u{0}b",
        ] {
            assert_eq!(clean_url(bad, &s), None, "{bad:?}");
        }
    }

    #[test]
    fn srcset_is_rebuilt_from_checked_candidates() {
        let s = web();
        assert_eq!(
            clean_srcset("a.png 1x,  https://x.test/b.png 2x", &s).as_deref(),
            Some("a.png 1x, https://x.test/b.png 2x")
        );
        assert_eq!(
            clean_srcset("a.png 480w, b.png 1.5x, c.png", &s).as_deref(),
            Some("a.png 480w, b.png 1.5x, c.png")
        );
        assert_eq!(
            clean_srcset("a.png, b.png", &s).as_deref(),
            Some("a.png, b.png")
        );
        // Without whitespace the comma is inside one URL, which is refused.
        assert_eq!(clean_srcset("a.png,b.png", &s), None);
        // An entity is not decoded here (the parser already did); this is a relative path.
        assert!(clean_url("jav&#x09;ascript:alert(1)", &s).is_some());
        for bad in [
            "a.png 1x, javascript:alert(1) 2x",
            "data:image/png;base64,AAA 1x",
            "a.png 1y",
            "a.png (x)",
            "a.png 1x 2x",
            "a.png 1.x",
            ",,,",
            "",
            "a.png 123456w",
        ] {
            assert_eq!(clean_srcset(bad, &s), None, "{bad:?}");
        }
    }
}
