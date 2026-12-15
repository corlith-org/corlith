//! Cross-origin requests: off unless `[api] cors_origins` lists origins.
//!
//! A listed origin is answered with exactly that origin in `Access-Control-Allow-Origin`
//! (never `*`) and `Vary: Origin`, and **never** with `Access-Control-Allow-Credentials`:
//! a page of another origin can call the API with a token it holds (the `Authorization`
//! header), never with the visitor's session cookie. Origins are compared exactly in their
//! serialised form (`scheme://host[:port]`, lower case, no path).

use crate::error::{ApiError, Code};

/// Methods a cross-origin request may use.
pub const ALLOW_METHODS: &str = "GET, POST, PATCH, DELETE";
/// Request headers a cross-origin request may send.
pub const ALLOW_HEADERS: &str = "authorization, content-type, if-match, idempotency-key";
/// Response headers a cross-origin page may read.
pub const EXPOSE_HEADERS: &str = "etag, location, retry-after, x-request-id";
/// How long a browser may keep a preflight answer (seconds).
pub const MAX_AGE: &str = "600";

/// The origin allow-list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CorsPolicy {
    origins: Vec<String>,
}

/// `origin` in its serialised form, if it is one: `http` or `https`, a host, an optional
/// port, nothing else.
pub fn normalise_origin(origin: &str) -> Option<String> {
    let lower = origin.trim().to_ascii_lowercase();
    let (scheme, rest) = lower.split_once("://")?;
    if !matches!(scheme, "http" | "https") || rest.is_empty() {
        return None;
    }
    let (host, port) = if rest.starts_with('[') {
        let end = rest.find(']')?;
        let (host, after) = rest.split_at(end + 1);
        match after {
            "" => (host, None),
            _ => (host, Some(after.strip_prefix(':')?)),
        }
    } else {
        match rest.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (rest, None),
        }
    };
    if let Some(port) = port
        && (port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().is_err())
    {
        return None;
    }
    let host_ok = if let Some(inner) = host.strip_prefix('[') {
        inner
            .strip_suffix(']')
            .is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok())
    } else {
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    };
    if !host_ok {
        return None;
    }
    Some(match port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

impl CorsPolicy {
    /// The policy for `origins` (`[api] cors_origins`). `*`, paths and anything that is not
    /// an origin are refused.
    pub fn new(origins: &[String]) -> Result<Self, ApiError> {
        let mut checked = Vec::with_capacity(origins.len());
        for origin in origins {
            if origin.trim() == "*" {
                return Err(ApiError::with_message(
                    Code::ValidationFailed,
                    "api.cors_origins: `*` is not allowed; list each origin",
                ));
            }
            let normalised = normalise_origin(origin).ok_or_else(|| {
                ApiError::with_message(
                    Code::ValidationFailed,
                    format!(
                        "api.cors_origins: `{origin}` is not an origin (scheme://host[:port], no path)"
                    ),
                )
            })?;
            if !checked.contains(&normalised) {
                checked.push(normalised);
            }
        }
        Ok(Self { origins: checked })
    }

    pub fn is_enabled(&self) -> bool {
        !self.origins.is_empty()
    }

    /// The `Access-Control-Allow-Origin` value for a request from `origin`, if it is listed.
    pub fn allow(&self, origin: &str) -> Option<String> {
        let normalised = normalise_origin(origin)?;
        // A browser sends the origin as it serialises it; only an exact listed form matches.
        (self.origins.contains(&normalised) && origin == normalised).then_some(normalised)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_are_checked_and_normalised() {
        assert_eq!(
            normalise_origin("HTTPS://App.Example.org"),
            Some("https://app.example.org".to_owned())
        );
        assert_eq!(
            normalise_origin("http://localhost:5173"),
            Some("http://localhost:5173".to_owned())
        );
        assert_eq!(
            normalise_origin("http://[::1]:8080"),
            Some("http://[::1]:8080".to_owned())
        );
        assert_eq!(
            normalise_origin("http://[::1]"),
            Some("http://[::1]".to_owned())
        );
        for bad in [
            "http://[::1",
            "http://[::1]x",
            "http://[nope]",
            "*",
            "null",
            "app.example.org",
            "ftp://x.example",
            "https://x.example/",
            "https://x.example/path",
            "https://x.example:99999",
            "https://x.example:",
            "https://user@x.example",
            "https://",
            "https://x.example?q",
        ] {
            assert_eq!(normalise_origin(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_listed_origins_are_allowed_and_star_never() {
        assert_eq!(
            CorsPolicy::new(&["*".to_owned()]).expect_err("star").code,
            Code::ValidationFailed
        );
        assert!(CorsPolicy::new(&["https://x.example/app".to_owned()]).is_err());
        let off = CorsPolicy::default();
        assert!(!off.is_enabled());
        assert_eq!(off.allow("https://app.example.org"), None);
        let policy = CorsPolicy::new(&[
            "https://App.example.org".to_owned(),
            "https://app.example.org".to_owned(),
        ])
        .expect("valid");
        assert!(policy.is_enabled());
        assert_eq!(
            policy.allow("https://app.example.org"),
            Some("https://app.example.org".to_owned())
        );
        for other in [
            "https://evil.example",
            "http://app.example.org",
            "https://app.example.org.evil.example",
            "https://APP.example.org",
            "null",
        ] {
            assert_eq!(policy.allow(other), None, "{other}");
        }
    }
}
