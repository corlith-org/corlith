//! Property tests of the three parsers that face hostile input: the slug cleaner, the path
//! canonicaliser and the token replacer, plus the redirect target check.

use corlith_paths::canonical::{canonicalise, encode, is_forbidden, resolve};
use corlith_paths::pattern::{Pattern, TokenValues};
use corlith_paths::reserved::Reserved;
use corlith_paths::slug::{
    MAX_PATH_CHARS, MAX_SEGMENT_CHARS, MAX_SEGMENTS, clean_alias, clean_segment, fit_alias,
};
use corlith_paths::target::{Target, parse_target};
use proptest::prelude::*;

/// Text with the characters that matter here: separators, escapes, dots, slashes,
/// backslashes, braces, controls, invisible characters, several scripts and combining marks.
fn hostile() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "a",
        "Z",
        "0",
        "-",
        "_",
        ".",
        "..",
        "/",
        "//",
        "\\",
        "%",
        "%2F",
        "%5c",
        "%2e",
        "%00",
        "%C3%A9",
        "%zz",
        "?",
        "#",
        "{",
        "}",
        "{title}",
        "{{",
        " ",
        "\t",
        "\r\n",
        "\u{0}",
        "\u{202e}",
        "\u{200b}",
        "\u{feff}",
        "é",
        "e\u{301}",
        "ß",
        "İ",
        "Σ",
        "ς",
        "Ж",
        "日",
        "न",
        "\u{94d}",
        "ﬁ",
        "Ⅻ",
        "🙂",
        "ǅ",
        "javascript:",
        "https://",
        "@",
        ":",
    ]);
    prop::collection::vec(pieces, 0..24).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn cleaned_segments_are_slugs(text in hostile(), transliterate in any::<bool>()) {
        let slug = clean_segment(&text, transliterate);
        prop_assert!(slug.chars().count() <= MAX_SEGMENT_CHARS);
        prop_assert!(!slug.starts_with('-') && !slug.ends_with('-'));
        prop_assert!(!slug.contains("--"));
        prop_assert!(slug.chars().all(|c| c == '-' || c.is_alphanumeric()
            || unicode_normalization::char::is_combining_mark(c)));
        prop_assert!(!slug.chars().any(is_forbidden));
        prop_assert_eq!(clean_segment(&slug, transliterate), slug.clone());
        // A cleaned segment is already canonical as a path.
        if !slug.is_empty() {
            let path = format!("/{slug}");
            prop_assert_eq!(canonicalise(&encode(&path)), Some(path));
        }
    }

    #[test]
    fn aliases_are_bounded_canonical_paths(text in hostile()) {
        for alias in [clean_alias(&text, true), fit_alias(&text, true)].into_iter().flatten() {
            prop_assert!(alias.starts_with('/') && !alias.starts_with("//"));
            prop_assert!(alias.chars().count() <= MAX_PATH_CHARS);
            prop_assert!(alias.split('/').skip(1).count() <= MAX_SEGMENTS);
            prop_assert_eq!(canonicalise(&encode(&alias)), Some(alias.clone()));
            prop_assert_eq!(clean_alias(&alias, true), Ok(alias.clone()));
        }
    }

    #[test]
    fn canonical_paths_are_safe_and_stable(raw in hostile()) {
        let raw = format!("/{raw}");
        if let Some(canonical) = canonicalise(&raw) {
            prop_assert!(canonical.starts_with('/'));
            prop_assert!(!canonical.starts_with("//") && !canonical.contains('\\'));
            prop_assert!(!canonical.chars().any(is_forbidden));
            prop_assert!(canonical == "/" || !canonical.ends_with('/'));
            prop_assert!(!canonical.split('/').any(|s| s == "." || s == ".."));
            prop_assert_eq!(canonical.to_lowercase(), canonical.clone());
            // One spelling: the encoded form decodes to the same path, and is not a variant.
            let spelled = encode(&canonical);
            prop_assert_eq!(canonicalise(&spelled), Some(canonical.clone()));
            let resolved = resolve(&spelled).expect("canonical");
            prop_assert!(!resolved.variant);
            prop_assert!(!spelled.starts_with("//"));
            // Decoded once only: a literal `%` (from `%25`) is spelled `%25` again.
            if canonical.contains('%') {
                prop_assert!(spelled.contains("%25"));
            }
        }
    }

    #[test]
    fn patterns_replace_tokens_once(source in hostile(), title in hostile()) {
        let values = TokenValues {
            title: title.clone(),
            subtype: "page".into(),
            subtype_label: "Page".into(),
            id: "id".into(),
            created: chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
            site: "Site".into(),
            parents: vec![title.clone(), title.clone()],
            language: "fr".into(),
        };
        // Each parent passes through the cleaner on its own: a parent's title can never add
        // a segment.
        let parents = Pattern::parse("{parents}").expect("valid");
        prop_assert_eq!(parents.render(&values, |_| "x".to_owned()), "x/x");
        if let Ok(pattern) = Pattern::parse(&source) {
            // A value is copied, never parsed again: a pattern of only `{title}` gives the
            // title back exactly, whatever it contains.
            let only = Pattern::parse("{title}").expect("valid");
            prop_assert_eq!(only.render(&values, str::to_owned), title.clone());
            let rendered = pattern.render(&values, |_| String::new());
            // With empty values, what is left is the pattern's literal text.
            prop_assert!(rendered.chars().count() <= source.chars().count());
            // Round trip through its serialized form.
            let json = serde_json::to_value(&pattern).expect("json");
            prop_assert_eq!(serde_json::from_value::<Pattern>(json).expect("parses"), pattern);
        }
    }

    #[test]
    fn redirect_targets_never_leave_the_site_unless_http(input in hostile()) {
        for candidate in [input.clone(), format!("/{input}"), format!("https://example.org/{input}")] {
            match parse_target(&candidate) {
                Ok(Target::Internal(path)) => {
                    prop_assert!(path.starts_with('/'));
                    prop_assert!(!path.starts_with("//") && !path.contains('\\'));
                    prop_assert!(path.chars().all(|c| c.is_ascii_graphic()));
                }
                Ok(Target::External(url)) => {
                    prop_assert!(url.starts_with("http://") || url.starts_with("https://"));
                    let authority = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
                    prop_assert!(!authority.contains('@'));
                    prop_assert!(url.chars().all(|c| c.is_ascii_graphic()));
                }
                Err(_) => {}
            }
        }
    }

    #[test]
    fn reserved_prefixes_hold_for_every_spelling(case in "[aA][dD][mM][iI][nN]", rest in hostile()) {
        let reserved = Reserved::from_routes(["/admin/{x}"]);
        let path = format!("/{case}/{rest}");
        if let Ok(alias) = clean_alias(&path, true) {
            prop_assert!(reserved.is_reserved(&alias), "{alias}");
        }
        if let Some(canonical) = canonicalise(&path) {
            prop_assert!(reserved.is_reserved(&canonical), "{canonical}");
        }
    }
}
