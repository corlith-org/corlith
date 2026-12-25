//! Origins, the site's base URL and the same-origin checks every redirect goes through.

use std::fmt;

use axum::http::Uri;
use corlith_core::{Error, Result};

/// A web origin: scheme, host and port (RFC 6454), normalized for comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    /// Parse the origin of an absolute `http`/`https` URL (or of a bare origin such as an
    /// `Origin` header value). Anything else, including `null`, yields `None`.
    pub fn parse(url: &str) -> Option<Self> {
        let uri: Uri = url.parse().ok()?;
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        };
        let host = uri.host()?.to_ascii_lowercase();
        if host.is_empty() {
            return None;
        }
        Some(Self {
            port: uri.port_u16().unwrap_or(default_port),
            scheme,
            host,
        })
    }

    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// `host[:port]`, the port omitted when it is the scheme default.
    pub fn authority(&self) -> String {
        if self.port == if self.is_https() { 443 } else { 80 } {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme, self.authority())
    }
}

/// The public base URL of the site (`app.base_url`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseUrl {
    origin: Origin,
}

impl BaseUrl {
    pub fn parse(url: &str) -> Result<Self> {
        Origin::parse(url)
            .map(|origin| Self { origin })
            .ok_or_else(|| Error::config(format!("invalid base URL `{url}`")))
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Cookies must be `Secure` and HSTS sent when the site is served over https.
    pub fn is_https(&self) -> bool {
        self.origin.is_https()
    }

    /// Whether browsers treat pages of this address as a secure context, which is where they offer
    /// encryption to scripts: https, or this machine itself.
    pub fn is_secure_context(&self) -> bool {
        let host = self.origin.host.as_str();
        self.is_https()
            || host == "localhost"
            || host.ends_with(".localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    }

    /// Absolute URL for a local path (which must start with `/`).
    pub fn absolute(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    /// Whether `url` (absolute) has this site's origin.
    pub fn is_same_origin(&self, url: &str) -> bool {
        Origin::parse(url).is_some_and(|origin| origin == self.origin)
    }

    /// Turn a redirect target into a safe local path: same-origin absolute URLs are reduced
    /// to their path and query, local paths are kept, anything else is `None`.
    pub fn local_target(&self, target: &str) -> Option<String> {
        if let Some(path) = local_path(target) {
            return Some(path.to_owned());
        }
        if !self.is_same_origin(target) {
            return None;
        }
        let uri: Uri = target.parse().ok()?;
        let path = uri.path_and_query().map_or("/", |pq| pq.as_str());
        local_path(path).map(str::to_owned)
    }
}

/// `Some(path)` when `path` is a same-origin path: it starts with exactly one `/` and holds
/// no backslash or control character, so no browser can read it as another host
/// (`//evil.example`, `/\evil.example`, `\/evil.example`).
pub fn local_path(path: &str) -> Option<&str> {
    let safe = path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && !path.chars().any(char::is_control);
    safe.then_some(path)
}

/// `path` with what a header cannot carry percent-encoded, as browsers do: every byte outside
/// printable ASCII, and spaces.
pub fn in_ascii(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            0x21..=0x7E => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes_origins() {
        let a = Origin::parse("HTTPS://Example.COM:443/path?q").expect("parses");
        let b = Origin::parse("https://example.com").expect("parses");
        assert_eq!(a, b);
        assert_eq!(a.to_string(), "https://example.com");
        assert!(a.is_https());
        assert_eq!(a.scheme(), "https");
        let dev = Origin::parse("http://localhost:5173").expect("parses");
        assert_eq!(dev.authority(), "localhost:5173");
        assert_ne!(dev, Origin::parse("http://localhost:5174").expect("parses"));
        assert_ne!(b, Origin::parse("http://example.com").expect("parses"));
        for bad in ["null", "/relative", "ftp://example.com", "", "http://"] {
            assert!(Origin::parse(bad).is_none(), "{bad}");
        }
    }

    /// Where a browser offers encryption to scripts.
    #[test]
    fn a_secure_context_is_https_or_this_machine() {
        for (url, secure) in [
            ("https://site.example", true),
            ("http://localhost:8000", true),
            ("http://admin.localhost", true),
            ("http://127.0.0.1:8000", true),
            ("http://[::1]:8000", true),
            ("http://site.example", false),
            ("http://192.168.1.10", false),
            ("http://notlocalhost", false),
            ("http://localhost.example", false),
        ] {
            let base = BaseUrl::parse(url).expect("valid");
            assert_eq!(base.is_secure_context(), secure, "{url}");
        }
    }

    #[test]
    fn base_url_checks() {
        let base = BaseUrl::parse("https://site.example").expect("valid");
        assert!(base.is_https());
        assert_eq!(base.origin().to_string(), "https://site.example");
        assert_eq!(base.absolute("/a?b=1"), "https://site.example/a?b=1");
        assert!(base.is_same_origin("https://site.example/x"));
        assert!(!base.is_same_origin("https://site.example.evil/x"));
        assert!(matches!(BaseUrl::parse("nope"), Err(Error::Config(_))));
    }

    #[test]
    fn only_local_targets_survive() {
        let base = BaseUrl::parse("http://site.example").expect("valid");
        assert_eq!(base.local_target("/a/b?c").as_deref(), Some("/a/b?c"));
        assert_eq!(
            base.local_target("http://site.example/x?y=1").as_deref(),
            Some("/x?y=1")
        );
        assert_eq!(
            base.local_target("http://site.example").as_deref(),
            Some("/")
        );
        for bad in [
            "//evil.example/",
            "/\\evil.example",
            "\\/evil.example",
            "https://evil.example/",
            "http://site.example.evil.example/",
            "javascript:alert(1)",
            "relative",
            "/a\nb",
            "",
        ] {
            assert_eq!(base.local_target(bad), None, "{bad:?}");
        }
    }
}
