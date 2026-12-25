//! What a plugin route's answer may contain once it leaves the sandbox.
//!
//! [`harden_response`] is the one place a plugin's response is checked. The rule: **a
//! plugin response carries each header at most once, only allow-listed headers, only
//! allow-listed content types, never a status the browser would act on, and is never
//! cacheable by a shared cache.** In detail:
//!
//! * only `content-type`, `cache-control`, `content-language`, `content-disposition` (one form: a
//!   download under a plain name that fits the type), `etag` and `last-modified`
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
//!   switch protocols or redirect, but for one case: an empty `303` answering a `POST` may
//!   name a `location` on exactly a host the plugin holds `redirect:<host>` for. A UI
//!   document is answered with `2xx`, `4xx` or `5xx` only;
//! * calendars, feeds and library files are typed JSON ([`TypedReply`]) the host turns into
//!   the real thing; their JSON itself is never sent to a browser;
//! * `x-content-type-options: nosniff` and a sandboxing content security policy are
//!   always added.
//!
//! The headers of a [`PluginResponse`] are therefore unique by name: a caller may append
//! them as they are, or look one up with [`PluginResponse::header`].
//!
//! A webhook's answer goes to another service, not a browser: [`harden_webhook`] leaves only
//! a status and a short text of it.

use crate::bindings::corlith::plugin::types as wit;
use crate::capability::Capability;
use crate::declared::check_location;
use crate::services::{CALENDAR_REPLY, Calendar, FEED_REPLY, FILE_REPLY, Feed, FileReply};
use crate::ui::{self, UI_CONTENT_TYPE, UiDocument};
use corlith_core::{Error, Result};
use std::collections::BTreeSet;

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
    /// Set when the answer is a (validated) calendar, feed or library file, for the caller to
    /// write; `body` is empty and there is no `content-type` then.
    pub typed: Option<TypedReply>,
    /// Set for a `303`: the (validated) address on another site to send the visitor to.
    pub location: Option<String>,
}

/// A reply the host writes from typed data.
#[derive(Debug, Clone, PartialEq)]
pub enum TypedReply {
    /// To be sent as `text/calendar`.
    Calendar(Calendar),
    /// To be sent as `application/rss+xml`.
    Feed(Box<Feed>),
    /// To be sent as a download, if the visitor may have the file.
    File(FileReply),
}

/// All that is left of a webhook's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookReply {
    /// `2xx`, `4xx` or `5xx`.
    pub status: u16,
    /// To be sent as `text/plain`.
    pub text: String,
}

/// Longest text a webhook answers.
pub const MAX_WEBHOOK_TEXT: usize = 1_000;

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
    "content-disposition",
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

/// The name in `attachment; filename="…"`, the only form a package may write, or `None`.
fn download_name(value: &str) -> Option<&str> {
    let name = value
        .strip_prefix("attachment; filename=\"")?
        .strip_suffix('"')?;
    crate::services::check_file_name(name).ok()?;
    Some(name)
}

/// Whether a file called `name` may hold content of the type `essence`: nothing is saved under
/// a name that would open as something else.
fn fits_type(name: &str, essence: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, end)| end.to_lowercase());
    let known: &[&str] = match essence {
        "application/json" => &["json"],
        "text/plain" => &["txt", "md", "log"],
        "text/csv" => &["csv"],
        "image/png" => &["png"],
        "image/jpeg" => &["jpg", "jpeg"],
        "image/gif" => &["gif"],
        "image/webp" => &["webp"],
        _ => &[],
    };
    extension.is_some_and(|extension| known.contains(&extension.as_str()))
}

/// `Content-Disposition` for saving under `name`, whatever is in it (RFC 6266): ASCII only.
pub fn attachment(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " ._-()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}")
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
/// UI document against the plugin's `mount`. `redirects`: what is granted to the plugin, if
/// this answers a request that may be redirected (a `POST`).
pub(crate) fn harden_response(
    mut response: wit::Response,
    mount: &str,
    redirects: Option<&BTreeSet<Capability>>,
) -> Result<PluginResponse> {
    let status = response.status;
    if status == 303
        && let Some(granted) = redirects
    {
        return redirect(response, granted);
    }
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
    for (name, value) in std::mem::take(&mut response.headers) {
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
            "content-disposition" => download_name(&value).map(str::to_owned),
            _ => None,
        };
        match canonical {
            Some(canonical) => headers.push((name, canonical)),
            None => tracing::debug!(header = %name, "malformed plugin response header dropped"),
        }
    }
    let mut typed = None;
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
        Some(CALENDAR_REPLY | FEED_REPLY | FILE_REPLY) => {
            if status != 200 {
                return Err(Error::plugin(format!(
                    "a calendar, feed or file cannot be answered with status {status}"
                )));
            }
            typed = Some(typed_reply(
                essence.as_deref().unwrap_or_default(),
                &response.body,
            )?);
            response.body.clear();
            headers.retain(|(name, _)| name != "content-type");
            None
        }
        Some(essence) if ALLOWED_CONTENT_TYPES.contains(&essence) => None,
        Some(essence) => {
            return Err(Error::plugin(format!(
                "plugin responses may not use content type `{essence}`"
            )));
        }
    };
    // The name is written out once the type it must fit is known.
    let named = headers
        .iter()
        .position(|(name, _)| name == "content-disposition")
        .map(|index| headers.remove(index).1);
    if let (Some(name), Some(essence), 200) = (named, essence.as_deref(), status)
        && fits_type(&name, essence)
    {
        headers.push(("content-disposition".to_owned(), attachment(&name)));
    }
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
        typed,
        location: None,
    })
}

/// A `303` to another site: an address and nothing else.
fn redirect(response: wit::Response, granted: &BTreeSet<Capability>) -> Result<PluginResponse> {
    let mut locations = response
        .headers
        .into_iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("location"))
        .map(|(_, value)| value);
    let (Some(location), None, true) =
        (locations.next(), locations.next(), response.body.is_empty())
    else {
        return Err(Error::plugin("a redirect has one `location` and no body"));
    };
    check_location(&location, granted)?;
    Ok(PluginResponse {
        status: 303,
        headers: vec![("cache-control".to_owned(), "no-store".to_owned())],
        body: Vec::new(),
        ui: None,
        typed: None,
        location: Some(location),
    })
}

fn typed_reply(essence: &str, body: &[u8]) -> Result<TypedReply> {
    fn read<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T> {
        serde_json::from_slice(body)
            .map_err(|error| Error::plugin(format!("malformed typed reply: {error}")))
    }
    let invalid = |error: crate::services::ServiceError| Error::plugin(error.message);
    Ok(match essence {
        CALENDAR_REPLY => {
            let calendar: Calendar = read(body)?;
            calendar.check().map_err(invalid)?;
            TypedReply::Calendar(calendar)
        }
        FEED_REPLY => {
            let feed: Feed = read(body)?;
            feed.check().map_err(invalid)?;
            TypedReply::Feed(Box::new(feed))
        }
        _ => {
            let file: FileReply = read(body)?;
            file.check().map_err(invalid)?;
            TypedReply::File(file)
        }
    })
}

/// What is left of a webhook's answer: a status and a short text. No header of the plugin's
/// is sent.
pub(crate) fn harden_webhook(response: wit::Response) -> Result<WebhookReply> {
    let status = response.status;
    if !(200..=299).contains(&status) && !(400..=599).contains(&status) {
        return Err(Error::plugin(format!(
            "a webhook cannot be answered with status {status}"
        )));
    }
    if response.body.len() > MAX_WEBHOOK_TEXT {
        return Err(Error::plugin(format!(
            "a webhook answers at most {MAX_WEBHOOK_TEXT} bytes"
        )));
    }
    let text = String::from_utf8(response.body)
        .ok()
        .filter(|text| !text.chars().any(|c| c.is_control() && c != '\n'))
        .ok_or_else(|| Error::plugin("a webhook answers plain text"))?;
    Ok(WebhookReply { status, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a `GET` is answered.
    fn harden_response(response: wit::Response, mount: &str) -> Result<PluginResponse> {
        super::harden_response(response, mount, None)
    }

    fn redirect_to(location: &str) -> wit::Response {
        wit::Response {
            status: 303,
            headers: vec![("Location".to_owned(), location.to_owned())],
            body: Vec::new(),
        }
    }

    #[test]
    fn only_a_post_redirects_and_only_to_a_granted_host() {
        let granted = BTreeSet::from(["redirect:pay.example.com".parse().expect("valid")]);
        let post = |response| super::harden_response(response, "/plugins/x/", Some(&granted));
        let pay = "https://pay.example.com/checkout?id=1";
        let sent = post(redirect_to(pay)).expect("granted");
        assert_eq!((sent.status, sent.location.as_deref()), (303, Some(pay)));
        assert_eq!(sent.headers.len(), 1, "nothing else of the reply is kept");
        assert!(
            harden_response(redirect_to(pay), "/plugins/x/").is_err(),
            "a GET"
        );
        for bad in ["https://evil.example/", "/admin", "http://pay.example.com/"] {
            assert!(post(redirect_to(bad)).is_err(), "{bad}");
        }
        let mut twice = redirect_to(pay);
        twice
            .headers
            .push(("location".into(), "https://evil.example/".into()));
        assert!(post(twice).is_err());
        let mut body = redirect_to(pay);
        body.body = b"x".to_vec();
        assert!(post(body).is_err());
        let mut none = redirect_to(pay);
        none.headers.clear();
        assert!(post(none).is_err());
        for status in [301, 302, 307, 308] {
            let mut other = redirect_to(pay);
            other.status = status;
            assert!(post(other).is_err(), "{status}");
        }
    }

    #[test]
    fn typed_replies_are_validated_and_never_sent_as_they_are() {
        let calendar = br#"{"name":"Events","events":[]}"#;
        let typed = harden_response(response(Some(CALENDAR_REPLY), calendar), "/plugins/x/")
            .expect("valid");
        assert!(matches!(typed.typed, Some(TypedReply::Calendar(_))));
        assert!(typed.body.is_empty());
        assert_eq!(typed.header("content-type"), None);
        for kind in [CALENDAR_REPLY, FEED_REPLY, FILE_REPLY] {
            for body in [&b"{}"[..], b"not json", b"[]", b""] {
                assert!(
                    harden_response(response(Some(kind), body), "/plugins/x/").is_err(),
                    "{kind}: {body:?}"
                );
            }
        }
        let mut missing = response(Some(CALENDAR_REPLY), calendar);
        missing.status = 404;
        assert!(harden_response(missing, "/plugins/x/").is_err());
        // The real types stay the host's to write.
        for kind in ["text/calendar", "application/rss+xml", "application/pdf"] {
            assert!(harden_response(response(Some(kind), b"x"), "/plugins/x/").is_err());
        }
    }

    #[test]
    fn webhooks_answer_a_status_and_a_short_text() {
        let mut raw = response(Some("text/html"), b"ok");
        raw.headers.push(("set-cookie".into(), "a=b".into()));
        assert_eq!(
            harden_webhook(raw).expect("valid"),
            WebhookReply {
                status: 200,
                text: "ok".into()
            }
        );
        for status in [100, 301, 303, 304, 600] {
            let mut weird = response(None, b"");
            weird.status = status;
            assert!(harden_webhook(weird).is_err(), "{status}");
        }
        for body in [vec![b'a'; MAX_WEBHOOK_TEXT + 1], vec![0xff], vec![0x1b]] {
            assert!(harden_webhook(response(None, &body)).is_err());
        }
    }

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
        // A link may lead anywhere on this site, a form only to the plugin's own routes.
        let elsewhere =
            br#"{"version":1,"title":"t","body":[{"type":"link","text":"x","href":"//evil.example"}]}"#;
        assert!(
            harden_response(response(Some(UI_CONTENT_TYPE), elsewhere), "/plugins/x/").is_err()
        );
        let bad = br#"{"version":1,"title":"t","body":[{"type":"form","action":"/admin","submit":"x","fields":[]}]}"#;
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

    #[test]
    fn a_download_is_named_plainly_and_as_what_it_is() {
        let named = |kind: &'static str, value: &str, status: u16| {
            let mut raw = response(Some(kind), b"{}");
            raw.status = status;
            raw.headers
                .push(("Content-Disposition".to_owned(), value.to_owned()));
            let hardened = harden_response(raw, "/plugins/x/").expect("answers all the same");
            hardened.header("content-disposition").map(str::to_owned)
        };
        let of = |name: &str| format!("attachment; filename=\"{name}\"");
        assert_eq!(
            named("application/json", &of("export 1.json"), 200).as_deref(),
            Some("attachment; filename=\"export 1.json\"; filename*=UTF-8''export%201.json")
        );
        assert_eq!(
            named("text/csv", &of("Größe.csv"), 200).as_deref(),
            Some("attachment; filename=\"Gr__e.csv\"; filename*=UTF-8''Gr%C3%B6%C3%9Fe.csv")
        );
        for (kind, value) in [
            ("application/json", of("export.html")),
            ("application/json", of("export.json.exe")),
            ("text/plain", of("run.sh")),
            ("text/plain", of("export")),
            ("application/json", of("../export.json")),
            ("application/json", of(".json")),
            ("application/json", of("a\"; filename*=x.json")),
            ("application/json", of("%2e%2e.json")),
            ("application/json", "inline".to_owned()),
            ("application/json", "inline; filename=\"a.json\"".to_owned()),
            ("application/json", "attachment; filename=a.json".to_owned()),
        ] {
            assert_eq!(named(kind, &value, 200), None, "{kind} {value}");
        }
        assert_eq!(named("application/json", &of("a.json"), 404), None);
    }
}
