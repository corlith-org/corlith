//! Resolving the language of a request.
//!
//! [`resolve`] runs outermost, before routing: when the first path segment is the URL prefix
//! of an enabled language it is removed (`/fr/about` is routed as `/about`; the page keeps
//! the address the visitor used), otherwise the host name (when `resolution.domain` is on:
//! exact matches of configured `domain`s only — an unknown `Host` chooses nothing), then the
//! `Accept-Language` header (when `resolution.accept_language` is on: bounded parsing, enabled
//! languages only), then the site language. The result is [`RequestLanguage`] in the
//! request's extensions, with the [`DocumentLanguage`] the HTML root carries.
//!
//! Nothing here ever answers with a redirect: a language never sends a visitor elsewhere. A
//! prefixed path whose remainder could be read as another host (`/fr//evil.example`,
//! `/fr/\evil`) is not found rather than routed.
//!
//! For signed-in accounts the admin (`/admin/…`) follows the account's own choice when it made
//! one ([`apply_preference`], inside the session layer).

use std::convert::Infallible;

use axum::extract::{FromRequestParts, OriginalUri, Request, State};
use axum::http::header::{ACCEPT_LANGUAGE, HOST};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, Identifier, Result, msg};
use corlith_http::{DocumentLanguage, HttpError};
use serde::Serialize;

use super::{Direction, Language, LanguageSettings};
use crate::context::AppContext;

/// What decided a request's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageSource {
    /// The URL's first path segment.
    Url,
    /// The host name the request was sent to.
    Domain,
    /// The browser's `Accept-Language` header.
    Header,
    /// The signed-in account's own choice (the admin only).
    Preference,
    /// The web API's `language` query parameter (the API only: `crate::api`).
    Parameter,
    /// Nothing chose: the site language.
    Default,
}

impl LanguageSource {
    /// The cache context of a page that varies by this language (`corlith-cache` sources):
    /// the URL (prefix and host are both the URL) or the `Accept-Language` header. The
    /// account's own choice is per visitor, and such pages are never cached.
    pub fn cache_context(self) -> &'static str {
        match self {
            Self::Header => "language@header:accept-language",
            Self::Url | Self::Domain | Self::Default | Self::Preference | Self::Parameter => {
                "language@url"
            }
        }
    }
}

/// The language of the request (a request extension; [`FromRequestParts`] never fails: the
/// site language's defaults when nothing resolved one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestLanguage {
    pub code: String,
    pub name: String,
    pub direction: Direction,
    pub source: LanguageSource,
    /// The URL prefix of this language (`""`: none).
    pub prefix: String,
}

impl RequestLanguage {
    /// Mark `response` as varying by `Accept-Language` when the header decided its language —
    /// or would have, had it named one (`resolution.accept_language` on and no prefix or host
    /// chose): a shared cache keeps one answer per language, never serving one language's
    /// sitemap or feed for another (thirtieth review W5).
    pub fn vary(&self, response: &mut Response) {
        if self.source == LanguageSource::Header {
            response.headers_mut().append(
                axum::http::header::VARY,
                axum::http::HeaderValue::from_static("accept-language"),
            );
        }
    }

    pub(crate) fn of(
        settings: &LanguageSettings,
        language: &Language,
        source: LanguageSource,
    ) -> Self {
        Self {
            code: language.code.clone(),
            name: language.name.clone(),
            direction: language.direction,
            source,
            prefix: settings.prefix_of(language).to_owned(),
        }
    }

    /// The site language of `settings`, chosen by nothing.
    pub fn default_of(settings: &LanguageSettings) -> Self {
        Self::of(
            settings,
            settings.default_language(),
            LanguageSource::Default,
        )
    }

    /// What the HTML root carries.
    pub fn document(&self) -> DocumentLanguage {
        DocumentLanguage::new(&self.code, self.direction == Direction::Rtl)
    }
}

impl Default for RequestLanguage {
    fn default() -> Self {
        Self::default_of(&LanguageSettings::default())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestLanguage {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        Ok(parts
            .extensions
            .get::<RequestLanguage>()
            .cloned()
            .unwrap_or_default())
    }
}

/// Longest `Accept-Language` header read; a longer one is ignored as a whole.
pub const MAX_ACCEPT_LANGUAGE_BYTES: usize = 512;
/// Most ranges of an `Accept-Language` header looked at.
pub const MAX_ACCEPT_LANGUAGE_RANGES: usize = 16;

/// The enabled language `header` (an `Accept-Language` value) prefers, if any: ranges by
/// descending quality (ties in header order), each matched exactly, then by primary subtag
/// (`fr-ch` finds `fr`, `fr` finds the first `fr-…`). `*`, quality 0 and malformed ranges
/// choose nothing; a header over [`MAX_ACCEPT_LANGUAGE_BYTES`] is ignored.
pub fn from_accept_language<'a>(
    settings: &'a LanguageSettings,
    header: &str,
) -> Option<&'a Language> {
    if header.len() > MAX_ACCEPT_LANGUAGE_BYTES {
        return None;
    }
    let mut ranges: Vec<(u16, usize, String)> = Vec::new();
    for (position, part) in header
        .split(',')
        .take(MAX_ACCEPT_LANGUAGE_RANGES)
        .enumerate()
    {
        let mut pieces = part.split(';');
        let range = pieces
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let mut quality = 1000_u16;
        for parameter in pieces {
            let parameter = parameter.trim();
            if let Some(value) = parameter
                .strip_prefix("q=")
                .or_else(|| parameter.strip_prefix("Q="))
            {
                quality = parse_quality(value)?;
            }
        }
        if quality == 0 || range == "*" {
            continue;
        }
        let Ok(code) = super::code::parse(&range) else {
            continue;
        };
        ranges.push((quality, position, code));
    }
    ranges.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, _, wanted) in &ranges {
        if let Some(language) = settings.enabled().find(|language| &language.code == wanted) {
            return Some(language);
        }
        let primary = super::code::primary(wanted);
        if let Some(language) = settings
            .enabled()
            .find(|language| super::code::primary(&language.code) == primary)
        {
            return Some(language);
        }
    }
    None
}

/// An HTTP quality value (`0`, `0.5`, `1.000`) in thousandths; anything else fails the
/// whole header (`None`).
fn parse_quality(value: &str) -> Option<u16> {
    let value = value.trim();
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fraction: u16 = format!("{fraction:0<3}").parse().ok()?;
    match whole {
        "0" => Some(fraction),
        "1" if fraction == 0 => Some(1000),
        _ => None,
    }
}

/// The host name of `headers`' `Host` (lower case, port removed), if it is a plain one.
fn host(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(HOST)?.to_str().ok()?;
    let name = match value.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => value,
    };
    let name = name.to_ascii_lowercase();
    super::host_name(&name).then_some(name)
}

/// A prefixed path whose remainder could be read as another host: never routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unroutable;

/// What the URL decides: the language whose prefix the path starts with, and the path
/// without it. `Err` when the rest could be read as another host.
fn from_prefix<'a>(
    settings: &'a LanguageSettings,
    path: &str,
) -> std::result::Result<Option<(&'a Language, String)>, Unroutable> {
    let Some(rest) = path.strip_prefix('/') else {
        return Ok(None);
    };
    let (segment, remainder) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    if segment.is_empty() {
        return Ok(None);
    }
    let Some(language) = settings
        .enabled()
        .find(|language| settings.prefix_of(language) == segment)
    else {
        return Ok(None);
    };
    if remainder.starts_with("//") || remainder.starts_with("/\\") {
        return Err(Unroutable);
    }
    let stripped = if remainder.is_empty() {
        "/".to_owned()
    } else {
        remainder.to_owned()
    };
    Ok(Some((language, stripped)))
}

/// The language of a request with `path` and `headers` under `settings`, and the path to
/// route (the prefix removed). `Err` for a prefixed path that must not be routed.
pub fn decide(
    settings: &LanguageSettings,
    path: &str,
    headers: &HeaderMap,
) -> std::result::Result<(RequestLanguage, Option<String>), Unroutable> {
    if settings.resolution.url_prefix
        && let Some((language, stripped)) = from_prefix(settings, path)?
    {
        return Ok((
            RequestLanguage::of(settings, language, LanguageSource::Url),
            Some(stripped),
        ));
    }
    if settings.resolution.domain
        && let Some(name) = host(headers)
        && let Some(language) = settings
            .enabled()
            .find(|language| language.domain.as_deref() == Some(name.as_str()))
    {
        return Ok((
            RequestLanguage::of(settings, language, LanguageSource::Domain),
            None,
        ));
    }
    if settings.resolution.accept_language
        && let Some(language) = headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| from_accept_language(settings, value))
    {
        return Ok((
            RequestLanguage::of(settings, language, LanguageSource::Header),
            None,
        ));
    }
    // While `Accept-Language` may choose, the site language is also the header's answer (it
    // named nothing usable): the page varies by the header all the same, so a shared cache
    // never serves it for another language (thirteenth review D20).
    if settings.resolution.accept_language {
        return Ok((
            RequestLanguage::of(
                settings,
                settings.default_language(),
                LanguageSource::Header,
            ),
            None,
        ));
    }
    Ok((RequestLanguage::default_of(settings), None))
}

/// The outermost middleware (see the module documentation).
pub async fn resolve(State(ctx): State<AppContext>, mut request: Request, next: Next) -> Response {
    let settings = match ctx.languages.settings().await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(%error, "could not read the languages; using the site defaults");
            LanguageSettings::default()
        }
    };
    let (language, stripped) = match decide(&settings, request.uri().path(), request.headers()) {
        Ok(decided) => decided,
        Err(Unroutable) => return HttpError::from(Error::not_found("page")).into_response(),
    };
    // The path the site's routes see, whatever later decides the language (an admin
    // preference) or rewrites the URI (an alias): what [`page_path`] answers.
    let routed = RoutedPath(
        stripped
            .clone()
            .unwrap_or_else(|| request.uri().path().to_owned()),
    );
    request.extensions_mut().insert(routed);
    if let Some(path) = stripped {
        let original = request.uri().clone();
        let rewritten = match original.query() {
            Some(query) => format!("{path}?{query}"),
            None => path,
        };
        match rewritten.parse::<Uri>() {
            Ok(uri) => {
                if request.extensions().get::<OriginalUri>().is_none() {
                    request.extensions_mut().insert(OriginalUri(original));
                }
                *request.uri_mut() = uri;
            }
            Err(_) => return HttpError::from(Error::not_found("page")).into_response(),
        }
    }
    request.extensions_mut().insert(language.document());
    request.extensions_mut().insert(language.clone());
    let admin = super::interface::admin_path(request.uri().path());
    // The page cache keys every page by this language itself (`crate::pages`), so no page
    // can be served in another language than the one asked for.
    super::interface::enter(&ctx, language, admin, request, next).await
}

/// `path` (as the visitor asked for it) without `language`'s URL prefix, when the prefix
/// chose the language: the address the site's routes see (`/fr/about` → `/about`, `/fr` → `/`).
pub fn unprefixed<'a>(language: &RequestLanguage, path: &'a str) -> std::borrow::Cow<'a, str> {
    if language.source != LanguageSource::Url || language.prefix.is_empty() {
        return path.into();
    }
    let Some(rest) = path
        .strip_prefix('/')
        .and_then(|rest| rest.strip_prefix(language.prefix.as_str()))
    else {
        return path.into();
    };
    if rest.is_empty() {
        "/".into()
    } else if rest.starts_with('/') {
        rest.into()
    } else {
        path.into()
    }
}

/// The path of a request as the site's routes see it: the visitor's path without the URL
/// prefix of the language it named (`/fr/admin` → `/admin`), recorded by [`resolve`] before
/// anything else may change the request's language or rewrite its URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutedPath(pub String);

/// The path of the page `parts` asks for, as the visitor spelled it but without the language's
/// URL prefix (an alias stays an alias: the original URI where routing rewrote it). Decided on
/// the path the router routed ([`RoutedPath`]), never on the language's source: with an admin
/// language preference the language comes from the account, yet `/fr/admin` is still the
/// admin (fourteenth review E5).
pub fn page_path(parts: &Parts) -> String {
    if let Some(RoutedPath(path)) = parts.extensions.get::<RoutedPath>() {
        return path.clone();
    }
    let path = parts
        .extensions
        .get::<OriginalUri>()
        .map_or_else(|| parts.uri.path(), |uri| uri.0.path());
    match parts.extensions.get::<RequestLanguage>() {
        Some(language) => unprefixed(language, path).into_owned(),
        None => path.to_owned(),
    }
}

/// The key/value namespace of the accounts' admin language choices.
const PREFERENCES: &str = "language";

fn preference_key(account: uuid::Uuid) -> String {
    format!("admin:{}", account.hyphenated())
}

/// The admin language `account` chose (a configured, enabled code), if any.
pub async fn preference(ctx: &AppContext, account: uuid::Uuid) -> Result<Option<String>> {
    preference_in(&ctx.kv, account).await
}

/// [`preference`], read from `kv` (the site's key/value store): also the language of the mail
/// written to the account (`crate::mail`).
pub async fn preference_in(
    kv: &corlith_entity::KvStore,
    account: uuid::Uuid,
) -> Result<Option<String>> {
    let kv = kv.namespace(Identifier::new(PREFERENCES)?);
    Ok(kv
        .get(&preference_key(account))
        .await?
        .and_then(|value| value.as_str().map(str::to_owned)))
}

/// Record `code` (or forget the choice with `None`) as `account`'s admin language. The code
/// must be an enabled language.
pub async fn set_preference(
    ctx: &AppContext,
    account: uuid::Uuid,
    code: Option<&str>,
) -> Result<()> {
    let kv = ctx.kv.namespace(Identifier::new(PREFERENCES)?);
    match code {
        None => {
            kv.delete(&preference_key(account)).await?;
        }
        Some(code) => {
            let settings = ctx.languages.settings().await?;
            if !settings.enabled().any(|language| language.code == code) {
                return Err(Error::invalid(
                    "language",
                    msg!("kernel-language-not-a-site-language"),
                ));
            }
            kv.set(&preference_key(account), &serde_json::json!(code))
                .await?;
        }
    }
    Ok(())
}

/// Inside the session layer: on admin pages, a signed-in account's own choice of language
/// (when it made one, holds [`super::LANGUAGES_CHOOSE`] and the language is still enabled)
/// replaces what the request resolved to.
pub async fn apply_preference(
    State(ctx): State<AppContext>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    if !(path == "/admin" || path.starts_with("/admin/")) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    if let Ok(principal) = crate::principal::resolve(&ctx, &parts).await
        && let Some(account) = principal.user_id()
        && principal.can(super::LANGUAGES_CHOOSE)
        && let Ok(Some(code)) = preference(&ctx, account).await
        && let Ok(settings) = ctx.languages.settings().await
        && let Some(language) = settings.enabled().find(|language| language.code == code)
    {
        let chosen = RequestLanguage::of(&settings, language, LanguageSource::Preference);
        parts.extensions.insert(chosen.document());
        parts.extensions.insert(chosen.clone());
        return super::interface::enter(&ctx, chosen, true, Request::from_parts(parts, body), next)
            .await;
    }
    next.run(Request::from_parts(parts, body)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn settings() -> LanguageSettings {
        let mut settings = LanguageSettings::default();
        for (code, name, direction) in [
            ("fr", "Français", Direction::Ltr),
            ("fr-ca", "Français (Canada)", Direction::Ltr),
            ("ar", "العربية", Direction::Rtl),
        ] {
            settings.languages.push(Language {
                code: code.into(),
                name: name.into(),
                direction,
                enabled: true,
                prefix: None,
                domain: None,
            });
        }
        settings.languages.push(Language {
            code: "de".into(),
            name: "Deutsch".into(),
            direction: Direction::Ltr,
            enabled: false,
            prefix: None,
            domain: Some("de.example.org".into()),
        });
        settings
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).expect("name"),
                HeaderValue::from_str(value).expect("value"),
            );
        }
        map
    }

    #[test]
    fn the_prefix_decides_first_and_is_removed() {
        let settings = settings();
        let (language, path) = decide(&settings, "/fr/about", &HeaderMap::new()).expect("ok");
        assert_eq!(language.code, "fr");
        assert_eq!(language.source, LanguageSource::Url);
        assert_eq!(path.as_deref(), Some("/about"));
        let (language, path) = decide(&settings, "/fr", &HeaderMap::new()).expect("ok");
        assert_eq!((language.code.as_str(), path.as_deref()), ("fr", Some("/")));
        let (language, _) = decide(&settings, "/ar/x", &HeaderMap::new()).expect("ok");
        assert_eq!(language.direction, Direction::Rtl);
        assert!(language.document().rtl());
        // Not a prefix: the site language, the path untouched.
        let (language, path) = decide(&settings, "/france", &HeaderMap::new()).expect("ok");
        assert_eq!((language.code.as_str(), path), ("en", None));
        // A disabled language's prefix is no prefix.
        let (language, path) = decide(&settings, "/de/x", &HeaderMap::new()).expect("ok");
        assert_eq!((language.code.as_str(), path), ("en", None));
        // Case matters: prefixes are lower case.
        let (language, _) = decide(&settings, "/FR/x", &HeaderMap::new()).expect("ok");
        assert_eq!(language.code, "en");
    }

    #[test]
    fn a_remainder_that_names_another_host_is_refused() {
        let settings = settings();
        for path in ["/fr//evil.example/x", "/fr/\\evil.example", "/fr//"] {
            assert!(
                decide(&settings, path, &HeaderMap::new()).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn domains_and_headers_choose_only_when_enabled_and_only_configured_languages() {
        let mut settings = settings();
        settings.languages[1].domain = Some("fr.example.org".into());
        let host = headers(&[("host", "FR.example.org:8443")]);
        // Off by default.
        assert_eq!(decide(&settings, "/", &host).expect("ok").0.code, "en");
        settings.resolution.domain = true;
        let (language, _) = decide(&settings, "/", &host).expect("ok");
        assert_eq!(
            (language.code.as_str(), language.source),
            ("fr", LanguageSource::Domain)
        );
        // An unknown or malformed host chooses nothing; a disabled language's host neither.
        for value in [
            "evil.example",
            "fr.example.org.evil",
            "fr.example.org@evil",
            "de.example.org",
        ] {
            let (language, _) = decide(&settings, "/", &headers(&[("host", value)])).expect("ok");
            assert_eq!(language.code, "en", "{value}");
        }
        let accept = headers(&[("accept-language", "de;q=1, fr-CH;q=0.8, ar;q=0.9")]);
        assert_eq!(decide(&settings, "/", &accept).expect("ok").0.code, "en");
        settings.resolution.accept_language = true;
        let (language, _) = decide(&settings, "/", &accept).expect("ok");
        assert_eq!(
            (language.code.as_str(), language.source),
            ("ar", LanguageSource::Header)
        );
        // The prefix still wins over both.
        let (language, _) = decide(&settings, "/fr-ca/x", &accept).expect("ok");
        assert_eq!(language.code, "fr-ca");
    }

    #[test]
    fn accept_language_is_parsed_strictly_and_bounded() {
        let settings = settings();
        let pick = |header: &str| from_accept_language(&settings, header).map(|l| l.code.as_str());
        assert_eq!(pick("fr-CA"), Some("fr-ca"));
        assert_eq!(pick("fr-BE, en;q=0.5"), Some("fr"));
        assert_eq!(pick("es, *;q=0.1"), None);
        assert_eq!(pick("fr;q=0, en;q=0.2"), Some("en"));
        assert_eq!(pick("fr;q=1.5"), None);
        assert_eq!(pick("fr;q=abc"), None);
        assert_eq!(pick("<script>, ar"), Some("ar"));
        assert_eq!(pick(&format!("{}, fr", "x".repeat(600))), None);
        let many: Vec<String> = (0..40).map(|_| "es".to_owned()).collect();
        assert_eq!(pick(&format!("{}, fr", many.join(", "))), None);
        assert_eq!(parse_quality("0.5"), Some(500));
        assert_eq!(parse_quality("1"), Some(1000));
        assert_eq!(parse_quality("1.001"), None);
    }

    #[test]
    fn only_the_prefix_that_chose_the_language_is_removed_from_a_page_path() {
        let settings = settings();
        let (french, _) = decide(&settings, "/fr/about", &HeaderMap::new()).expect("ok");
        assert_eq!(unprefixed(&french, "/fr/about"), "/about");
        assert_eq!(unprefixed(&french, "/fr"), "/");
        assert_eq!(unprefixed(&french, "/fr/"), "/");
        assert_eq!(unprefixed(&french, "/france/x"), "/france/x");
        assert_eq!(unprefixed(&french, "/fr-ca/x"), "/fr-ca/x");
        assert_eq!(unprefixed(&french, "/admin"), "/admin");
        // A language not chosen by the URL leaves the path as it is.
        let (english, _) = decide(&settings, "/fr-x", &HeaderMap::new()).expect("ok");
        assert_eq!(unprefixed(&english, "/fr/about"), "/fr/about");

        let mut request = axum::http::Request::builder()
            .uri("/admin")
            .body(())
            .expect("request");
        request
            .extensions_mut()
            .insert(OriginalUri("/fr/admin".parse().expect("uri")));
        request.extensions_mut().insert(french);
        let (parts, ()) = request.into_parts();
        assert_eq!(page_path(&parts), "/admin");
        let (bare, ()) = axum::http::Request::builder()
            .uri("/fr/x")
            .body(())
            .expect("request")
            .into_parts();
        assert_eq!(page_path(&bare), "/fr/x");

        // Whatever chose the language afterwards (an admin preference), the routed path holds.
        let mut request = axum::http::Request::builder()
            .uri("/admin/nope")
            .body(())
            .expect("request");
        request
            .extensions_mut()
            .insert(OriginalUri("/fr/admin/nope".parse().expect("uri")));
        request
            .extensions_mut()
            .insert(RoutedPath("/admin/nope".to_owned()));
        let (preferred, _) = decide(&settings, "/x", &HeaderMap::new()).expect("ok");
        request.extensions_mut().insert(RequestLanguage {
            source: LanguageSource::Preference,
            ..preferred
        });
        let (parts, ()) = request.into_parts();
        assert_eq!(page_path(&parts), "/admin/nope");
    }

    #[test]
    fn cache_contexts_name_their_source() {
        assert_eq!(LanguageSource::Url.cache_context(), "language@url");
        assert_eq!(
            LanguageSource::Header.cache_context(),
            "language@header:accept-language"
        );
        assert_eq!(RequestLanguage::default().code, "en");
    }
}
