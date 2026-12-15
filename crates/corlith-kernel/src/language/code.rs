//! Language codes: well-formed BCP 47 language tags (RFC 5646), kept in one canonical
//! spelling — lower case — so that a code compares, keys a permission and names a document
//! the same way everywhere.
//!
//! Accepted: a primary language subtag (2–3 letters, or 5–8 letters), an optional script
//! (4 letters), an optional region (2 letters or 3 digits) and variants (5–8 letters or
//! digits, or a digit and 3 letters), separated by `-`, at most [`MAX_CODE_CHARS`] in all
//! (the width of the `langcode` columns). Extensions, private use, grandfathered tags and the
//! special codes `und`, `mul`, `mis` and `zxx` (which name no language a site is written in)
//! are refused. Tags are case-insensitive in BCP 47; Corlith stores them in lower case
//! (`pt-br`, `zh-hant`), which every browser and `hreflang` reader accepts.

/// Longest accepted code (the `langcode` columns hold 12 characters).
pub const MAX_CODE_CHARS: usize = 12;

/// Codes that name no language content is written in.
const SPECIAL: [&str; 4] = ["und", "mul", "mis", "zxx"];

/// `text` as a canonical language code (lower case), or why it is not one.
pub fn parse(text: &str) -> Result<String, &'static str> {
    let code = text.trim().to_ascii_lowercase();
    if code.is_empty() {
        return Err("is required");
    }
    if code.len() > MAX_CODE_CHARS {
        return Err("is longer than 12 characters");
    }
    if !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("may only hold letters, digits and hyphens");
    }
    let mut subtags = code.split('-');
    let language = subtags.next().unwrap_or_default();
    let alpha = |subtag: &str| subtag.bytes().all(|b| b.is_ascii_alphabetic());
    let digits = |subtag: &str| subtag.bytes().all(|b| b.is_ascii_digit());
    if !(alpha(language) && matches!(language.len(), 2 | 3 | 5..=8)) {
        return Err("does not start with a language subtag (such as `en` or `pt`)");
    }
    if SPECIAL.contains(&language) {
        return Err("names no language (`und`, `mul`, `mis` and `zxx` are not allowed)");
    }
    // Script, region and variants, in that order, each at most once (variants repeat).
    let mut stage = 0;
    let mut variants: Vec<&str> = Vec::new();
    for subtag in subtags {
        let script = subtag.len() == 4 && alpha(subtag);
        let region = (subtag.len() == 2 && alpha(subtag)) || (subtag.len() == 3 && digits(subtag));
        let variant = (matches!(subtag.len(), 5..=8)
            && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
            || (subtag.len() == 4
                && subtag.as_bytes()[0].is_ascii_digit()
                && subtag.bytes().all(|b| b.is_ascii_alphanumeric()));
        if script && stage < 1 {
            stage = 1;
        } else if region && stage < 2 {
            stage = 2;
        } else if variant && !variants.contains(&subtag) {
            stage = 3;
            variants.push(subtag);
        } else {
            return Err(
                "is not a well-formed language tag (language, then script, region and variants)",
            );
        }
    }
    Ok(code)
}

/// Whether `text` is a canonical code (as [`parse`] returns it).
pub fn is_canonical(text: &str) -> bool {
    parse(text).is_ok_and(|code| code == text)
}

/// The key of a code in permission and document names: `-` as `_` (`pt-br` → `pt_br`).
/// Codes never contain `_`, so the key names one code.
pub fn key(code: &str) -> String {
    code.replace('-', "_")
}

/// The primary language subtag of a canonical code (`pt-br` → `pt`).
pub fn primary(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_formed_tags_are_accepted_in_lower_case() {
        for (input, expected) in [
            ("en", "en"),
            ("EN", "en"),
            ("pt-BR", "pt-br"),
            ("zh-Hant", "zh-hant"),
            ("zh-Hant-TW", "zh-hant-tw"),
            ("es-419", "es-419"),
            ("sl-rozaj", "sl-rozaj"),
            ("de-1996", "de-1996"),
            ("ar", "ar"),
            ("  fa  ", "fa"),
        ] {
            assert_eq!(parse(input).as_deref(), Ok(expected), "{input}");
            assert!(is_canonical(expected));
        }
    }

    #[test]
    fn malformed_or_special_tags_are_refused() {
        for input in [
            "",
            "e",
            "englishes",
            "en_US",
            "en-",
            "-en",
            "en--us",
            "en-us-us",
            "en-Latn-Latn",
            "en-us-Latn",
            "und",
            "zxx",
            "mul",
            "x-private",
            "en-a-bbb",
            "en/../x",
            "en<script>",
            "zh-hant-tw-abcde",
            "1234",
            "en-rozaj-rozaj",
        ] {
            assert!(parse(input).is_err(), "{input}");
        }
        assert!(!is_canonical("pt-BR"));
    }

    #[test]
    fn keys_and_primary_subtags() {
        assert_eq!(key("pt-br"), "pt_br");
        assert_eq!(key("en"), "en");
        assert_eq!(primary("pt-br"), "pt");
        assert_eq!(primary("fr"), "fr");
    }
}
