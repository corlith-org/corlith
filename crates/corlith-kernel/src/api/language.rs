//! The language of a web API request.
//!
//! In order: the `language` query parameter (a configured, **enabled** language's code; given
//! at most once; anything else answers `invalid_query` without echoing the value), then the
//! language the site's resolution took from the URL (its prefix or host name), then
//! `Accept-Language` — read for every API request, whatever the site's pages do, with the
//! same strict, bounded parser as the pages (512 bytes, 16 ranges, quality values, enabled
//! languages only) — then the site language. The answer names its language in
//! `Content-Language`, and says `Vary: Accept-Language` whenever the header was consulted (also
//! when it named nothing usable and the site language answered), so no shared cache can serve
//! one language's answer for another (every answer is `no-store` besides).
//!
//! The operations never read the parameter themselves: [`normalise`] replaces whatever the
//! query held by exactly one `language` pair naming the language decided, so every list
//! cursor (whose fingerprint covers the query) is bound to it.

use axum::extract::Query;
use axum::http::header::ACCEPT_LANGUAGE;
use axum::http::{HeaderMap, Uri};
use corlith_api::{ApiError, LANGUAGE_PARAM};
use corlith_core::msg;

use crate::language::resolve::from_accept_language;
use crate::language::{LanguageSettings, LanguageSource, RequestLanguage};

/// What decided a request's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decided {
    pub language: RequestLanguage,
    /// `Accept-Language` was consulted (the answer varies by it).
    pub by_header: bool,
}

/// The language of an API request to `uri` with `headers`, which the site's resolution took
/// to be `resolved` (see the module documentation), and the refusal of its `language`
/// parameter when it names no enabled language: the request is then answered with that
/// error, in the language it has without the parameter.
pub(crate) fn decide(
    settings: &LanguageSettings,
    uri: &Uri,
    headers: &HeaderMap,
    resolved: &RequestLanguage,
) -> (Decided, Option<ApiError>) {
    match parameter(settings, uri) {
        Ok(Some(language)) => (
            Decided {
                language: RequestLanguage::of(settings, language, LanguageSource::Parameter),
                by_header: false,
            },
            None,
        ),
        Ok(None) => (without_parameter(settings, headers, resolved), None),
        Err(error) => (without_parameter(settings, headers, resolved), Some(error)),
    }
}

/// The language the `language` parameter of `uri` names, if it is given: an enabled
/// language's, given once (else the error, which never repeats the value).
fn parameter<'a>(
    settings: &'a LanguageSettings,
    uri: &Uri,
) -> Result<Option<&'a crate::language::Language>, ApiError> {
    // A query that does not parse is refused by the operation (`prepare`), in this language.
    let pairs: Vec<(String, String)> = Query::try_from_uri(uri)
        .map(|Query(pairs)| pairs)
        .unwrap_or_default();
    let mut given = pairs.iter().filter(|(key, _)| key == LANGUAGE_PARAM);
    if let Some((_, value)) = given.next() {
        if given.next().is_some() {
            return Err(ApiError::query(msg!(
                "kernel-api-given-once",
                key = LANGUAGE_PARAM
            )));
        }
        return crate::language::code::parse(value)
            .ok()
            .and_then(|code| settings.enabled().find(|language| language.code == code))
            .map(Some)
            .ok_or_else(|| ApiError::query(msg!("kernel-api-language-unknown")));
    }
    Ok(None)
}

/// The language of a request without the parameter: the URL's, else `Accept-Language`'s,
/// else the site language (the header consulted).
fn without_parameter(
    settings: &LanguageSettings,
    headers: &HeaderMap,
    resolved: &RequestLanguage,
) -> Decided {
    if matches!(
        resolved.source,
        LanguageSource::Url | LanguageSource::Domain
    ) && settings
        .enabled()
        .any(|language| language.code == resolved.code)
    {
        return Decided {
            language: resolved.clone(),
            by_header: false,
        };
    }
    let chosen = headers
        .get(ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| from_accept_language(settings, value))
        .unwrap_or_else(|| settings.default_language());
    Decided {
        language: RequestLanguage::of(settings, chosen, LanguageSource::Header),
        by_header: true,
    }
}

/// `pairs` (a request's query) with every `language` pair replaced by one naming `code`, the
/// language decided: what each operation reads and fingerprints its cursors with.
pub(crate) fn normalise(pairs: &mut Vec<(String, String)>, code: &str) {
    pairs.retain(|(key, _)| key != LANGUAGE_PARAM);
    pairs.push((LANGUAGE_PARAM.to_owned(), code.to_owned()));
}

/// Whether `key` is the language parameter (which every operation takes).
pub(crate) fn is_language(key: &str) -> bool {
    key == LANGUAGE_PARAM
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;
    use crate::language::{Direction, Language};

    fn settings() -> LanguageSettings {
        let mut settings = LanguageSettings::default();
        for (code, enabled) in [("fr", true), ("de", false)] {
            settings.languages.push(Language {
                code: code.into(),
                name: code.into(),
                direction: Direction::Ltr,
                enabled,
                prefix: None,
                domain: None,
            });
        }
        settings
    }

    /// The decision, the parameter accepted.
    fn ok(decision: (Decided, Option<ApiError>)) -> Decided {
        assert!(decision.1.is_none(), "{:?}", decision.1);
        decision.0
    }

    fn uri(text: &str) -> Uri {
        text.parse().expect("uri")
    }

    fn accept(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT_LANGUAGE,
            HeaderValue::from_str(value).expect("value"),
        );
        headers
    }

    #[test]
    fn the_parameter_wins_and_names_only_enabled_languages() {
        let settings = settings();
        let site = RequestLanguage::default_of(&settings);
        let decided = ok(decide(
            &settings,
            &uri("/api/v1/me?language=fr"),
            &accept("en"),
            &site,
        ));
        assert_eq!(decided.language.code, "fr");
        assert_eq!(decided.language.source, LanguageSource::Parameter);
        assert!(!decided.by_header);
        // Case is folded the way codes are stored.
        let decided = ok(decide(
            &settings,
            &uri("/api/v1?language=FR"),
            &HeaderMap::new(),
            &site,
        ));
        assert_eq!(decided.language.code, "fr");
        for bad in [
            "/api/v1?language=de",
            "/api/v1?language=es",
            "/api/v1?language=",
            "/api/v1?language=fr%0d%0aX-Injected:1",
            "/api/v1?language=fr&language=fr",
            "/api/v1?language=%3Cscript%3E",
        ] {
            let (answered, error) = decide(&settings, &uri(bad), &accept("fr"), &site);
            let error = error.expect(bad);
            assert_eq!(error.code, corlith_api::Code::InvalidQuery, "{bad}");
            assert!(!error.message.contains("script"), "{bad}: never echoed");
            // Answered in the language the request has without the parameter.
            assert_eq!(answered.language.code, "fr");
            assert!(answered.by_header);
        }
        let long = format!("/api/v1?language={}", "a".repeat(5000));
        assert!(
            decide(&settings, &uri(&long), &HeaderMap::new(), &site)
                .1
                .is_some()
        );
    }

    #[test]
    fn the_header_decides_otherwise_and_is_bounded() {
        let settings = settings();
        let site = RequestLanguage::default_of(&settings);
        let decided = ok(decide(
            &settings,
            &uri("/api/v1"),
            &accept("de;q=1, fr-CH;q=0.8"),
            &site,
        ));
        assert_eq!(decided.language.code, "fr");
        assert!(decided.by_header);
        // Pathological headers choose nothing: the site language, still varied by the header.
        for header in [
            "x".repeat(600),
            vec!["es"; 40].join(", ") + ", fr",
            "fr;q=2".to_owned(),
            "fr;q=0.5;q=abc".to_owned(),
            "*".to_owned(),
        ] {
            let decided = ok(decide(&settings, &uri("/api/v1"), &accept(&header), &site));
            assert_eq!(decided.language.code, "en", "{header}");
            assert!(decided.by_header);
        }
        let decided = ok(decide(&settings, &uri("/api/v1"), &HeaderMap::new(), &site));
        assert_eq!(
            (decided.language.code.as_str(), decided.by_header),
            ("en", true)
        );
    }

    #[test]
    fn a_url_prefix_decides_before_the_header() {
        let settings = settings();
        let french = settings.language("fr").expect("fr");
        let prefixed = RequestLanguage::of(&settings, french, LanguageSource::Url);
        let decided = ok(decide(&settings, &uri("/api/v1"), &accept("en"), &prefixed));
        assert_eq!(decided.language.code, "fr");
        assert!(!decided.by_header);
    }

    #[test]
    fn the_query_holds_exactly_the_language_decided() {
        let mut pairs = vec![
            ("language".to_owned(), "FR".to_owned()),
            ("limit".to_owned(), "5".to_owned()),
            ("language".to_owned(), "de".to_owned()),
        ];
        normalise(&mut pairs, "fr");
        assert_eq!(
            pairs,
            vec![
                ("limit".to_owned(), "5".to_owned()),
                ("language".to_owned(), "fr".to_owned()),
            ]
        );
        assert!(is_language("language") && !is_language("languages"));
    }
}
