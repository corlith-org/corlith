//! What the port shows before the code is given, and to everybody who has not given it: a page that
//! asks for the code, and "not set up yet" everywhere else.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, ORIGIN, REFERRER_POLICY,
    RETRY_AFTER, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use corlith_core::{Text, msg};
use corlith_http::headers::SEC_FETCH_SITE;
use corlith_http::html::escape;
use corlith_http::url::Origin;
use corlith_i18n::Message;
use sha2::{Digest as _, Sha256};

/// What every address says that has nothing to say.
pub const NOT_YET: &str = "This site is not set up yet.\n";
/// Names of the server that were asked for and are not known, told in the log.
const TOLD: usize = 5;

/// The answer to a change no page of the setup sent.
const NOT_OURS: &str = "This was not sent from the setup page itself. If it was, the output of the \
                        command says what to do.\n";

/// The names the setup is reached under.
#[derive(Debug, Default)]
pub struct Hosts {
    names: Vec<String>,
    /// The origins its own page has under them.
    origins: Vec<Origin>,
    told: Mutex<BTreeSet<String>>,
}

/// The host of `authority` (`name:port`, `[::1]:port`), in lower case and without a dot at its end.
fn host_of(authority: &str) -> &str {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => authority.split(':').next().unwrap_or(authority),
    };
    host.strip_suffix('.').unwrap_or(host)
}

fn header<'a>(headers: &'a HeaderMap, name: &axum::http::HeaderName) -> Option<&'a str> {
    // Two of them are nobody's: which one counts would be a matter of opinion.
    let mut all = headers.get_all(name).iter();
    let value = all.next()?.to_str().ok()?;
    all.next().is_none().then_some(value)
}

/// Whether nobody can make `host` point here: an address in numbers, or this machine's own name.
fn is_no_name(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok() || host.eq_ignore_ascii_case("localhost")
}

/// Whether `host` can be repeated in the log.
fn is_plain(host: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-.".contains(&byte);
    !host.is_empty() && host.len() <= 253 && host.bytes().all(plain)
}

impl Hosts {
    /// `names`, and the site's address if that is given already, for a setup that listens on
    /// `port`. A name stands for https, and for both schemes on that port; a whole origin
    /// (`http://name:8000`) for itself as well.
    pub fn new(names: &[String], base_url: Option<&str>, port: u16) -> Self {
        let mut hosts = Self::default();
        for name in names.iter().map(String::as_str).chain(base_url) {
            let whole = Origin::parse(name);
            let authority = whole.as_ref().map_or(name.to_owned(), Origin::authority);
            let host = host_of(&authority).to_ascii_lowercase();
            let mut origins = vec![
                format!("http://{host}:{port}"),
                format!("https://{host}:{port}"),
            ];
            if whole.is_none() {
                origins.push(format!("https://{name}"));
            }
            let origins = origins.iter().filter_map(|origin| Origin::parse(origin));
            hosts.origins.extend(whole.iter().cloned().chain(origins));
            hosts.names.push(host);
        }
        hosts
    }

    fn named(&self, host: &str) -> bool {
        self.names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(host))
    }

    /// Whether the request was sent to this server and not to a name somebody else made point at
    /// it (DNS rebinding): an address in numbers has no name that could.
    pub fn knows(&self, headers: &HeaderMap) -> bool {
        let Some(authority) = header(headers, &HOST) else {
            return false;
        };
        let host = host_of(authority);
        if is_no_name(host) {
            return true;
        }
        let known = self.named(host);
        if !known && is_plain(host) {
            self.tell(host);
        }
        known
    }

    /// Say in the log how a name or an origin is allowed: whoever set up a proxy under it wonders.
    fn tell(&self, host: &str) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        if told.len() < TOLD && told.insert(host.to_owned()) {
            tracing::warn!(
                host,
                "setup was asked for under a name it does not know; if it is yours, start again \
                 with --host {host}"
            );
        }
    }

    /// The origin of a request that changes something, if a page of the setup itself sent it: the
    /// address the request was sent to, or one of the named origins whole. A name alone is not
    /// enough, since something else may answer under it at another port or over plain http.
    pub fn own_origin(&self, headers: &HeaderMap) -> Option<Origin> {
        if header(headers, &SEC_FETCH_SITE).is_some_and(|site| site != "same-origin") {
            return None;
        }
        let origin = Origin::parse(header(headers, &ORIGIN)?)?;
        let host = header(headers, &HOST)?;
        let asked = Origin::parse(&format!("{}://{host}", origin.scheme()));
        let same = is_no_name(host_of(host)) && asked.is_some_and(|asked| asked == origin);
        // A proxy may have put another name in `Host`.
        if same || self.origins.contains(&origin) {
            return Some(origin);
        }
        // Unless the browser said above that this comes from another site.
        if is_plain(host_of(&origin.authority())) {
            self.tell(&origin.to_string());
        }
        None
    }
}

/// The answer to a change without an own origin.
pub fn not_ours() -> Response {
    plain(StatusCode::FORBIDDEN, NOT_OURS)
}

/// `status` and `text`, and nothing about the server.
pub fn plain(status: StatusCode, text: &str) -> Response {
    let mut response = (status, text.to_owned()).into_response();
    guarded(&mut response, "default-src 'none'; frame-ancestors 'none'");
    response
}

/// The answer of every address but the setup's own.
pub fn not_yet() -> Response {
    plain(StatusCode::SERVICE_UNAVAILABLE, NOT_YET)
}

fn guarded(response: &mut Response, policy: &str) {
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    if let Ok(policy) = HeaderValue::from_str(policy) {
        headers.insert(CONTENT_SECURITY_POLICY, policy);
    }
}

/// The page's own look: before the code nothing else is served.
const STYLE: &str = "\
:root{color-scheme:light dark}\
body{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
font-family:system-ui,sans-serif;line-height:1.5;color:#1f2937;background:#f9fafb}\
main{width:min(30rem,100vw - 2rem);padding:2rem 0}\
h1{font-size:1.5rem;margin:0 0 .75rem}p{margin:0 0 .75rem}a{color:#1d4ed8}\
code{font-family:ui-monospace,monospace;overflow-wrap:anywhere}\
label{display:block;font-weight:600;margin-top:1.25rem}\
input{box-sizing:border-box;width:100%;min-height:3rem;margin:.25rem 0 1rem;padding:.5rem .75rem;\
font:1.125rem ui-monospace,monospace;color:inherit;background:#fff;border:1px solid #6b7280;\
border-radius:.375rem}\
input[aria-invalid]{border:2px solid #b91c1c}.error{color:#b91c1c;font-weight:600;margin:0}\
button{min-height:3rem;padding:.5rem 1.25rem;font:inherit;font-weight:600;color:#fff;\
background:#1d4ed8;border:0;border-radius:.375rem;cursor:pointer}\
:focus-visible{outline:3px solid #1d4ed8;outline-offset:2px}\
nav{margin-top:1.5rem}nav a{margin-inline-end:1rem}\
@media (prefers-color-scheme:dark){body{color:#e5e7eb;background:#111827}a{color:#93c5fd}\
input{background:#1f2937;border-color:#9ca3af}input[aria-invalid]{border-color:#fca5a5}\
.error{color:#fca5a5}:focus-visible{outline-color:#93c5fd}}";

/// Why the code is asked for again.
#[derive(Debug, Clone, Copy)]
pub enum Again {
    Wrong,
    /// There is a new code.
    New,
    Wait(Duration),
}

/// The page that asks for the code, in the language of the task. Plain HTML: no script and no
/// other file of the server. Without `there_is_one` it says how another browser gets one.
pub fn page(
    languages: &[(&str, &str)],
    code: &str,
    again: Option<Again>,
    there_is_one: bool,
) -> Response {
    let say = |message: Message| escape(&Text::from(message).current());
    let title = say(msg!("first-run-title"));
    let (status, error) = match again {
        None => (StatusCode::OK, None),
        Some(Again::Wrong) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some(msg!("first-run-code-wrong")),
        ),
        Some(Again::New) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some(msg!("first-run-code-new")),
        ),
        Some(Again::Wait(wait)) => (
            StatusCode::TOO_MANY_REQUESTS,
            Some(msg!(
                "first-run-code-wait",
                minutes = wait.as_secs().div_ceil(60).max(1)
            )),
        ),
    };
    let (problem, described, invalid) = match error {
        Some(error) => (
            format!("<p class=\"error\" id=\"code-error\">{}</p>", say(error)),
            "code-help code-error",
            " aria-invalid=\"true\"",
        ),
        None => (String::new(), "code-help", ""),
    };
    let others: String = languages
        .iter()
        .filter(|(other, _)| *other != code)
        .map(|(other, name)| {
            format!("<a href=\"/setup?language={other}\" hreflang=\"{other}\" lang=\"{other}\">{name}</a>")
        })
        .collect();
    let file = super::CODE_FILE.to_owned();
    let help = if there_is_one {
        msg!("first-run-code-help", file = file)
    } else {
        let minutes = super::web::SILENCE.as_secs() / 60;
        msg!("first-run-code-held", file = file, minutes = minutes)
    };
    let body = format!(
        "<!doctype html><html lang=\"{code}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\"><title>{title}</title>\
         <style>{STYLE}</style></head><body><main><h1>{title}</h1><p>{intro}</p>\
         <form method=\"post\" action=\"/setup/code?language={code}\">\
         <label for=\"code\">{label}</label><p id=\"code-help\">{help}</p>{problem}\
         <input id=\"code\" name=\"code\" type=\"text\" required autofocus autocomplete=\"off\" \
         autocapitalize=\"characters\" autocorrect=\"off\" spellcheck=\"false\" maxlength=\"64\" \
         enterkeyhint=\"go\" aria-describedby=\"{described}\"{invalid}>\
         <button type=\"submit\">{submit}</button></form>\
         <nav aria-label=\"{language}\">{others}</nav></main></body></html>",
        intro = say(msg!("first-run-code-intro")),
        label = say(msg!("first-run-code-label")),
        help = say(help),
        submit = say(msg!("first-run-code-submit")),
        language = say(msg!("first-run-language")),
    );
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    if let Some(Again::Wait(wait)) = again {
        headers.insert(RETRY_AFTER, HeaderValue::from(wait.as_secs().max(1)));
    }
    let policy = format!(
        "default-src 'none'; style-src 'sha256-{}'; base-uri 'none'; form-action 'self'; \
         frame-ancestors 'none'",
        STANDARD.encode(Sha256::digest(STYLE.as_bytes()))
    );
    guarded(&mut response, &policy);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            let name = axum::http::HeaderName::try_from(*name).expect("a name");
            headers.append(name, value.parse().expect("a value"));
        }
        headers
    }

    #[test]
    fn only_addresses_and_known_names_are_this_server() {
        let hosts = Hosts::new(
            &["Setup.Example.org".into()],
            Some("https://example.com"),
            8080,
        );
        for host in [
            "127.0.0.1:9000",
            "[::1]:9000",
            "192.0.2.7",
            "localhost:9000",
            "LOCALHOST",
            "setup.example.org",
            "example.com:8443",
        ] {
            assert!(hosts.knows(&headers(&[("host", host)])), "{host}");
        }
        for host in [
            "evil.example",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "example.com.evil.example",
            "",
        ] {
            assert!(!hosts.knows(&headers(&[("host", host)])), "{host}");
        }
        assert!(!hosts.knows(&HeaderMap::new()));
        let two = headers(&[("host", "localhost"), ("host", "evil.example")]);
        assert!(!hosts.knows(&two));
    }

    #[test]
    fn a_change_comes_from_the_setups_own_page() {
        let hosts = Hosts::new(
            &[
                "setup.example.org".into(),
                "http://plain.example.org".into(),
            ],
            Some("https://cms.example.com"),
            9000,
        );
        let own = |pairs: &[(&str, &str)]| hosts.own_origin(&headers(pairs)).is_some();
        let here = ("host", "127.0.0.1:9000");
        assert!(own(&[here, ("origin", "http://127.0.0.1:9000")]));
        assert!(own(&[
            here,
            ("origin", "http://127.0.0.1:9000"),
            ("sec-fetch-site", "same-origin")
        ]));
        // Through a proxy that gives the server another name, or passes its own on.
        for ours in [
            "https://setup.example.org",
            "http://setup.example.org:9000",
            "https://cms.example.com",
            "https://cms.example.com:9000",
            "http://plain.example.org",
        ] {
            assert!(own(&[here, ("origin", ours)]), "{ours}");
            let host = ours.split_once("://").expect("a scheme").1;
            assert!(own(&[("host", host), ("origin", ours)]), "{ours}");
        }
        // The same names, and something else that answers under them.
        for (host, foreign) in [
            ("cms.example.com", "http://cms.example.com:9999"),
            ("cms.example.com", "http://cms.example.com"),
            ("setup.example.org", "http://setup.example.org"),
            ("setup.example.org", "https://setup.example.org:9999"),
            ("plain.example.org", "https://plain.example.org"),
        ] {
            assert!(!own(&[here, ("origin", foreign)]), "{foreign}");
            assert!(!own(&[("host", host), ("origin", foreign)]), "{foreign}");
        }
        for foreign in [
            "http://evil.example",
            "http://127.0.0.1:8000",
            "null",
            "http://localhost:9000",
        ] {
            assert!(!own(&[here, ("origin", foreign)]), "{foreign}");
        }
        assert!(!own(&[here]), "no origin at all");
        assert!(!own(&[
            here,
            ("origin", "http://127.0.0.1:9000"),
            ("sec-fetch-site", "cross-site")
        ]));
    }

    /// BN10: a proxy that rewrites `Host` shows the page, and the log says how it gets further.
    #[test]
    fn an_origin_nobody_named_is_told_a_few_times() {
        let hosts = Hosts::new(&[], None, 9000);
        let ask = |origin: &str, site: &str| {
            let sent = [
                ("host", "127.0.0.1:9000"),
                ("origin", origin),
                ("sec-fetch-site", site),
            ];
            assert!(hosts.own_origin(&headers(&sent)).is_none());
        };
        ask("https://evil.example", "cross-site");
        assert!(hosts.told.lock().expect("told").is_empty());
        for number in 0..20 {
            ask(&format!("https://cms{number}.example.com"), "same-origin");
        }
        let told = hosts.told.lock().expect("told");
        assert_eq!(told.len(), TOLD);
        assert!(told.contains("https://cms0.example.com"));
    }
}
