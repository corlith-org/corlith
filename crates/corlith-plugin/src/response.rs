//! What a plugin route's answer may contain once it leaves the sandbox.
//!
//! [`harden_response`] is the one place a plugin's response is checked. The rule: **a
//! plugin response carries each header at most once, only allow-listed headers, only
//! allow-listed content types, never a status the browser would act on, and is never
//! cacheable by a shared cache.** In detail:
//!
//! * only `content-type`, `cache-control`, `content-language`, `etag` and `last-modified`
//!   pass, and a response naming any of them twice is refused (a second `content-type`
//!   could otherwise turn a JSON answer into a same-origin script);
//! * the content type must be one of [`ALLOWED_CONTENT_TYPES`] (no HTML, SVG or script),
//!   parsed strictly (`type/subtype` and parameters only; a comma — browsers take the last
//!   type of a list — a control or non-ASCII byte, or a malformed part refuses the
//!   response) and re-serialised from the essence plus an allow-listed `charset`;
//! * every other value is re-serialised from its parsed form (`etag`, an HTTP date for
//!   `last-modified`, language tags for `content-language`) or dropped, so a caller that
//!   inserts the headers as they are never inserts a byte the plugin chose freely;
//! * every response is produced for one request, so `cache-control` is rewritten to
//!   `private` (or `no-store`): `public`, `s-maxage` and unknown directives are dropped,
//!   and a response without one gets `private, no-cache`;
//! * statuses `1xx` and `3xx` (other than an empty `304`) are refused: a plugin cannot
//!   redirect (it may not set `location`) or switch protocols; a UI document is answered
//!   with `2xx`, `4xx` or `5xx` only;
//! * `x-content-type-options: nosniff` and a sandboxing content security policy are
//!   always added.
//!
//! The headers of a [`PluginResponse`] are therefore unique by name: a caller may append
//! them as they are, or look one up with [`PluginResponse::header`].

use crate::bindings::corlith::plugin::types as wit;
use crate::ui::{self, UI_CONTENT_TYPE, UiDocument};
use corlith_core::{Error, Result};

/// A plugin's answer, with headers already filtered and hardened (each name at most once).
#[derive(Debug, Clone, PartialEq)]
pub struct PluginResponse {
    /// `2xx`, `4xx`, `5xx` or an empty `304`; never `1xx` or another `3xx`. A UI document
    /// keeps the status the plugin chose (the page should be rendered with it).
    pub status: u16,
    /// Unique by (lowercase) name.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Set when the body is a (validated) declarative UI document.
    pub ui: Option<UiDocument>,
}

impl PluginResponse {
    /// The value of header `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Response headers a plugin may set (no `set-cookie`, `location`, CSP overrides…).
pub const ALLOWED_RESPONSE_HEADERS: &[&str] = &[
    "content-type",
    "cache-control",
    "content-language",
    "etag",
    "last-modified",
];

/// Content types a plugin may serve. No HTML, SVG or script: plugins never ship code to
/// browsers.
pub const ALLOWED_CONTENT_TYPES: &[&str] = &[
    UI_CONTENT_TYPE,
    "application/json",
    "text/plain",
    "text/csv",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
];

/// `charset` values a text content type may carry (everything else refuses the response).
pub const ALLOWED_CHARSETS: &[&str] = &["utf-8", "us-ascii"];

/// A `token` of RFC 9110 (the type, subtype and parameter names of a media type).
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

/// Parse a `content-type` strictly (RFC 9110 `media-type`: `type "/" subtype *( OWS ";"
/// OWS parameter )`, nothing else) and re-serialise it from the parsed essence plus an
/// allow-listed `charset`; any other parameter is dropped. A comma anywhere (browsers
/// take the *last* type of a comma list), a control or non-ASCII byte, an empty or
/// malformed part, a repeated or unknown charset refuses the response. Returns the
/// essence (lowercase) and the serialised value.
fn parse_content_type(value: &str) -> Result<(String, String)> {
    let refuse = |why: &str| {
        Err(Error::plugin(format!(
            "plugin response has an unusable content type ({why})"
        )))
    };
    if value.contains(',') {
        return refuse("a comma-separated list");
    }
    if value
        .bytes()
        .any(|byte| !(byte == b' ' || byte == b'\t' || byte.is_ascii_graphic()))
    {
        return refuse("a control or non-ASCII character");
    }
    let mut parts = value.split(';');
    let essence = parts.next().unwrap_or_default().trim();
    let Some((kind, subtype)) = essence.split_once('/') else {
        return refuse("no `type/subtype`");
    };
    if !is_token(kind) || !is_token(subtype) {
        return refuse("a malformed `type/subtype`");
    }
    let essence = essence.to_ascii_lowercase();
    let mut charset: Option<String> = None;
    for parameter in parts {
        let parameter = parameter.trim_matches(|c| c == ' ' || c == '\t');
        if parameter.is_empty() {
            // `text/plain;` (an empty parameter) is tolerated by the grammar's OWS.
            continue;
        }
        let Some((name, raw)) = parameter.split_once('=') else {
            return refuse("a parameter without a value");
        };
        if !is_token(name) {
            return refuse("a malformed parameter name");
        }
        let unquoted = match raw.strip_prefix('"') {
            Some(rest) => match rest.strip_suffix('"') {
                Some(inner) if !inner.contains(['"', '\\']) => inner,
                _ => return refuse("a malformed quoted parameter"),
            },
            None if is_token(raw) => raw,
            None => return refuse("a malformed parameter value"),
        };
        if name.eq_ignore_ascii_case("charset") {
            let lower = unquoted.to_ascii_lowercase();
            if charset.is_some() || !ALLOWED_CHARSETS.contains(&lower.as_str()) {
                return refuse("a repeated or unsupported charset");
            }
            charset = Some(lower);
        }
    }
    let serialised = match charset {
        Some(charset) if essence.starts_with("text/") || essence.ends_with("json") => {
            format!("{essence}; charset={charset}")
        }
        _ => essence.clone(),
    };
    Ok((essence, serialised))
}

/// An `entity-tag` (`"…"` or `W/"…"` with `etagc` characters), or `None`.
fn canonical_etag(value: &str) -> Option<String> {
    let value = value.trim();
    let (weak, quoted) = match value.strip_prefix("W/") {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    if inner.len() > 256
        || !inner
            .bytes()
            .all(|byte| byte == 0x21 || (0x23..=0x7e).contains(&byte))
    {
        return None;
    }
    Some(format!("{}\"{inner}\"", if weak { "W/" } else { "" }))
}

/// An IMF-fixdate (`Sun, 06 Nov 1994 08:49:37 GMT`), or `None`.
fn canonical_http_date(value: &str) -> Option<String> {
    const DAYS: &[&str] = &["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: &[&str] = &[
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let value = value.trim();
    let digits =
        |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_digit());
    let mut fields = value.split(' ');
    let (Some(day), Some(date), Some(month), Some(year), Some(time), Some("GMT"), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return None;
    };
    let day = day.strip_suffix(',')?;
    let mut clock = time.split(':');
    let well_formed = DAYS.contains(&day)
        && digits(date, 2)
        && MONTHS.contains(&month)
        && digits(year, 4)
        && (0..3).all(|_| clock.next().is_some_and(|part| digits(part, 2)))
        && clock.next().is_none();
    well_formed.then(|| value.to_owned())
}

/// A list of language tags (`en`, `de-CH`), re-joined, or `None`.
fn canonical_languages(value: &str) -> Option<String> {
    let tags: Vec<&str> = value.split(',').map(str::trim).collect();
    let valid = |tag: &str| {
        let mut subtags = tag.split('-');
        subtags.next().is_some_and(|primary| {
            (1..=8).contains(&primary.len()) && primary.bytes().all(|b| b.is_ascii_alphabetic())
        }) && subtags.all(|subtag| {
            (1..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    };
    (!tags.is_empty() && tags.len() <= 8 && tags.iter().all(|tag| valid(tag)))
        .then(|| tags.join(", "))
}

/// `cache-control` directives a plugin may keep (besides `private`, which is forced).
const KEPT_CACHE_DIRECTIVES: &[&str] = &["no-cache", "must-revalidate"];

/// The `cache-control` a per-request plugin response is sent with.
fn private_cache_control(requested: Option<&str>) -> String {
    let Some(requested) = requested else {
        return "private, no-cache".to_owned();
    };
    let directives: Vec<String> = requested
        .split(',')
        .map(|directive| directive.trim().to_ascii_lowercase())
        .filter(|directive| !directive.is_empty())
        .collect();
    if directives.iter().any(|directive| directive == "no-store") {
        return "no-store".to_owned();
    }
    let mut kept = vec!["private".to_owned()];
    for directive in directives {
        let max_age = directive
            .strip_prefix("max-age=")
            .and_then(|seconds| seconds.parse::<u32>().ok());
        if let Some(seconds) = max_age {
            kept.push(format!("max-age={seconds}"));
        } else if KEPT_CACHE_DIRECTIVES.contains(&directive.as_str()) {
            kept.push(directive);
        }
    }
    kept.dedup();
    kept.join(", ")
}

/// Filter and normalise a plugin's response (see the module documentation), validating a
/// UI document against the plugin's `mount`.
pub(crate) fn harden_response(response: wit::Response, mount: &str) -> Result<PluginResponse> {
    let status = response.status;
    let empty_not_modified = status == 304 && response.body.is_empty();
    if !(200..=599).contains(&status) || ((300..400).contains(&status) && !empty_not_modified) {
        return Err(Error::plugin(format!(
            "plugin returned status {status}; plugin responses may not redirect or use \
             informational statuses"
        )));
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut essence = None;
    for (name, value) in response.headers {
        let name = name.to_ascii_lowercase();
        if !ALLOWED_RESPONSE_HEADERS.contains(&name.as_str())
            || value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
        {
            continue;
        }
        if seen.contains(&name) {
            return Err(Error::plugin(format!(
                "plugin response repeats the `{name}` header"
            )));
        }
        seen.push(name.clone());
        // Every value is parsed and re-serialised: the caller never receives a byte the
        // plugin chose beyond what the grammar allows.
        let canonical = match name.as_str() {
            "content-type" => {
                let (parsed, serialised) = parse_content_type(&value)?;
                essence = Some(parsed);
                Some(serialised)
            }
            "cache-control" => Some(value),
            "etag" => canonical_etag(&value),
            "last-modified" => canonical_http_date(&value),
            "content-language" => canonical_languages(&value),
            _ => None,
        };
        match canonical {
            Some(canonical) => headers.push((name, canonical)),
            None => tracing::debug!(header = %name, "malformed plugin response header dropped"),
        }
    }
    let ui = match essence.as_deref() {
        None if response.body.is_empty() => None,
        None => {
            return Err(Error::plugin(
                "plugin response has a body but no content type",
            ));
        }
        Some(UI_CONTENT_TYPE) => {
            if (300..400).contains(&status) {
                return Err(Error::plugin(format!(
                    "a UI document cannot be answered with status {status}"
                )));
            }
            Some(
                ui::parse_document(&response.body, mount)
                    .map_err(|error| Error::plugin(format!("invalid UI document: {error}")))?,
            )
        }
        Some(essence) if ALLOWED_CONTENT_TYPES.contains(&essence) => None,
        Some(essence) => {
            return Err(Error::plugin(format!(
                "plugin responses may not use content type `{essence}`"
            )));
        }
    };
    let requested_cache = headers
        .iter()
        .position(|(name, _)| name == "cache-control")
        .map(|index| headers.remove(index).1);
    headers.push((
        "cache-control".to_owned(),
        private_cache_control(requested_cache.as_deref()),
    ));
    headers.push(("x-content-type-options".to_owned(), "nosniff".to_owned()));
    headers.push((
        "content-security-policy".to_owned(),
        "default-src 'none'; sandbox".to_owned(),
    ));
    Ok(PluginResponse {
        status,
        headers,
        body: response.body,
        ui,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(content_type: Option<&str>, body: &[u8]) -> wit::Response {
        wit::Response {
            status: 200,
            headers: content_type
                .map(|value| vec![("Content-Type".to_owned(), value.to_owned())])
                .unwrap_or_default(),
            body: body.to_vec(),
        }
    }

    #[test]
    fn hardens_responses() {
        let mut raw = response(Some("text/plain; charset=utf-8"), b"hi");
        raw.headers.extend([
            ("Set-Cookie".to_owned(), "session=stolen".to_owned()),
            ("Location".to_owned(), "https://evil.example/".to_owned()),
            (
                "Content-Security-Policy".to_owned(),
                "default-src *".to_owned(),
            ),
            (
                "Cache-Control".to_owned(),
                "no-store\r\nx-injected: 1".to_owned(),
            ),
            ("ETag".to_owned(), "\"1\"".to_owned()),
        ]);
        let hardened = harden_response(raw, "/plugins/x/").expect("ok");
        let names: Vec<&str> = hardened.headers.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "content-type",
                "etag",
                "cache-control",
                "x-content-type-options",
                "content-security-policy"
            ]
        );
        assert_eq!(hardened.header("Cache-Control"), Some("private, no-cache"));
        assert_eq!(
            hardened.header("content-security-policy"),
            Some("default-src 'none'; sandbox")
        );
        assert_eq!(hardened.header("set-cookie"), None);
    }

    #[test]
    fn refuses_repeated_headers_and_keeps_caching_private() {
        let mut twice = response(Some("application/json"), b"{}");
        twice
            .headers
            .push(("content-type".to_owned(), "text/javascript".to_owned()));
        let error = harden_response(twice, "/plugins/x/").expect_err("repeated");
        assert!(error.to_string().contains("`content-type`"), "{error}");
        let mut cached = response(Some("application/json"), b"{}");
        cached.headers.push(("ETag".to_owned(), "\"a\"".to_owned()));
        cached.headers.push(("etag".to_owned(), "\"b\"".to_owned()));
        assert!(harden_response(cached, "/plugins/x/").is_err());
        for (requested, expected) in [
            ("public, max-age=600", "private, max-age=600"),
            ("s-maxage=600, proxy-revalidate", "private"),
            (
                "no-cache, must-revalidate, immutable",
                "private, no-cache, must-revalidate",
            ),
            ("max-age=x, private", "private"),
            ("public, no-store", "no-store"),
        ] {
            let mut raw = response(Some("application/json"), b"{}");
            raw.headers
                .push(("Cache-Control".to_owned(), requested.to_owned()));
            let hardened = harden_response(raw, "/plugins/x/").expect("ok");
            assert_eq!(
                hardened.header("cache-control"),
                Some(expected),
                "{requested}"
            );
        }
    }

    #[test]
    fn restricts_content_types_and_status() {
        for bad in [
            "text/html",
            "image/svg+xml",
            "application/javascript",
            "text/html; x=1",
        ] {
            assert!(harden_response(response(Some(bad), b"<script>"), "/plugins/x/").is_err());
        }
        assert!(harden_response(response(None, b"body"), "/plugins/x/").is_err());
        assert!(harden_response(response(None, b""), "/plugins/x/").is_ok());
        for status in [100, 101, 199, 301, 302, 307, 600, 999] {
            let mut weird = response(None, b"");
            weird.status = status;
            assert!(harden_response(weird, "/plugins/x/").is_err(), "{status}");
        }
        let mut not_modified = response(None, b"");
        not_modified.status = 304;
        assert!(harden_response(not_modified, "/plugins/x/").is_ok());
        let mut with_body = response(Some("text/plain"), b"x");
        with_body.status = 304;
        assert!(harden_response(with_body, "/plugins/x/").is_err());
        for status in [201, 404, 500] {
            let mut fine = response(Some("text/plain"), b"x");
            fine.status = status;
            assert_eq!(
                harden_response(fine, "/plugins/x/").expect("ok").status,
                status
            );
        }
    }

    #[test]
    fn validates_ui_documents() {
        let good = serde_json::to_vec(&UiDocument::new("t")).expect("json");
        let ok =
            harden_response(response(Some(UI_CONTENT_TYPE), &good), "/plugins/x/").expect("valid");
        assert_eq!(ok.ui, Some(UiDocument::new("t")));
        let bad =
            br#"{"version":1,"title":"t","body":[{"type":"link","text":"x","href":"/admin"}]}"#;
        let error = harden_response(response(Some(UI_CONTENT_TYPE), bad), "/plugins/x/")
            .expect_err("escapes mount");
        assert!(error.to_string().contains("invalid UI document"), "{error}");
        let mut not_modified = response(Some(UI_CONTENT_TYPE), b"");
        not_modified.status = 304;
        assert!(harden_response(not_modified, "/plugins/x/").is_err());
        let mut missing = response(Some(UI_CONTENT_TYPE), &good);
        missing.status = 404;
        assert_eq!(
            harden_response(missing, "/plugins/x/").expect("ok").status,
            404
        );
    }
}
