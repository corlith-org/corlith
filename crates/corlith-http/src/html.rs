//! Escaping for the two contexts this crate writes into: HTML text/attributes and JSON
//! embedded in a `<script>` element.

use serde::Serialize;

/// Escape text for an HTML text node or a quoted attribute value.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

/// Serialize `value` as JSON that is safe to place verbatim inside a `<script>` element.
///
/// `<`, `>`, `&`, U+2028 and U+2029 become `\uXXXX` escapes, which are valid JSON (and
/// JavaScript) string escapes, so the payload can never close the element, open a comment
/// or break a JavaScript parser. These characters only ever occur inside JSON strings, so
/// replacing them in the serialized text is exact. HTML entities are never used: the
/// browser does not decode them inside a script element.
pub fn script_json(value: &impl Serialize) -> serde_json::Result<String> {
    let json = serde_json::to_string(value)?;
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(c),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn escapes_html_metacharacters() {
        assert_eq!(
            escape(r#"<a href="x">'&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&#x27;&amp;&#x27;&lt;/a&gt;"
        );
        assert_eq!(escape("plain"), "plain");
    }

    #[test]
    fn script_json_cannot_close_the_element_and_round_trips() {
        let value = json!({ "x": "</script><!-- & \u{2028}\u{2029} -->" });
        let out = script_json(&value).expect("serializes");
        assert!(!out.contains('<') && !out.contains('>') && !out.contains('&'));
        assert!(!out.contains('\u{2028}') && !out.contains('\u{2029}'));
        assert!(out.contains("\\u003c/script\\u003e"));
        let back: serde_json::Value = serde_json::from_str(&out).expect("still JSON");
        assert_eq!(back, value);
    }
}
