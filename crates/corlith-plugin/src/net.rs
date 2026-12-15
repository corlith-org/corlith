//! Destination checks for `http-fetch` (server-side request forgery defence).
//!
//! Everything here is pure so it can be tested exhaustively. The broker applies the checks
//! in two steps: [`check_url`] before any network activity (scheme, allowlist, no IP
//! literals, no credentials or custom ports), then [`check_resolved`] on the addresses the
//! host name resolved to. The resolved addresses are handed to the [`Host`](crate::Host)
//! so the actual connection is pinned to them (no second lookup, no DNS rebinding).

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use reqwest::Url;

use crate::capability::HostName;

/// A URL that passed [`check_url`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// The normalized URL (fragment removed).
    pub url: Url,
    pub host: HostName,
    /// The scheme's default port (custom ports are refused).
    pub port: u16,
}

/// Why a destination was refused. The text is safe to show to the plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied(pub String);

impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn denied<T>(why: impl Into<String>) -> Result<T, Denied> {
    Err(Denied(why.into()))
}

/// Check a guest-supplied URL against the plugin's granted host allowlist.
///
/// `allow_http` permits plain `http` (development only); `https` is always allowed.
pub fn check_url(
    url: &str,
    allowlist: &BTreeSet<HostName>,
    allow_http: bool,
) -> Result<Destination, Denied> {
    let Ok(mut parsed) = Url::parse(url) else {
        return denied("malformed URL");
    };
    let port = match parsed.scheme() {
        "https" => 443,
        "http" if allow_http => 80,
        "http" => return denied("only https URLs are allowed"),
        _ => return denied("only https URLs are allowed"),
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return denied("URLs with credentials are not allowed");
    }
    if parsed.port().is_some() {
        return denied("custom ports are not allowed");
    }
    // `domain()` is `None` both for host-less URLs and for IP literals (which the URL
    // parser also produces from forms such as `2130706433` or `0x7f.1`).
    let host = match (parsed.domain(), parsed.host_str()) {
        (Some(domain), _) => domain.to_owned(),
        (None, Some(_)) => return denied("IP address literals are not allowed"),
        (None, None) => return denied("URL has no host"),
    };
    let Ok(host) = HostName::new(host) else {
        return denied("host is not an allowed host name");
    };
    if !allowlist.contains(&host) {
        return denied(format!("host `{host}` is not in the plugin's allowlist"));
    }
    parsed.set_fragment(None);
    Ok(Destination {
        url: parsed,
        host,
        port,
    })
}

/// Refuse the destination unless every resolved address is publicly routable.
pub fn check_resolved(addresses: &[IpAddr]) -> Result<(), Denied> {
    if addresses.is_empty() {
        return denied("host did not resolve");
    }
    match addresses.iter().find(|ip| !is_public(**ip)) {
        Some(ip) => denied(format!(
            "host resolves to a non-public address ({ip}); refusing"
        )),
        None => Ok(()),
    }
}

/// Whether `ip` is a globally routable unicast address: not loopback, private, link-local,
/// shared (CGNAT), documentation, benchmarking, multicast, reserved or unspecified, and
/// not an IPv6 form embedding such an IPv4 address.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0                                   // 0.0.0.0/8 "this network"
        || (a == 100 && (64..=127).contains(&b))    // 100.64.0.0/10 shared / CGNAT
        || (a == 192 && b == 0 && c == 0)           // 192.0.0.0/24 IETF assignments
        || (a == 192 && b == 88 && c == 99)         // 192.88.99.0/24 6to4 relay
        || (a == 198 && (18..=19).contains(&b))     // 198.18.0.0/15 benchmarking
        || a >= 240) // 240.0.0.0/4 reserved
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = embedded_v4(ip) {
        return is_public_v4(v4);
    }
    let segments = ip.segments();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (segments[0] & 0xfe00) == 0xfc00                     // fc00::/7 unique local
        || (segments[0] & 0xffc0) == 0xfe80                     // fe80::/10 link-local
        || (segments[0] & 0xffc0) == 0xfec0                     // fec0::/10 site-local
        || (segments[0] == 0x2001 && segments[1] == 0x0db8)     // 2001:db8::/32 docs
        || (segments[0] == 0x2001 && segments[1] < 0x0200)      // 2001::/23 IETF (Teredo…)
        || (segments[0] == 0x0100 && segments[1..4] == [0, 0, 0]) // 100::/64 discard
        || segments[0] == 0) // ::/16 remaining reserved (IPv4-compatible etc.)
}

/// The IPv4 address carried by IPv4-mapped (`::ffff:a.b.c.d`), NAT64 (`64:ff9b::/96`)
/// and 6to4 (`2002::/16`) addresses.
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let from = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    if let Some(v4) = ip.to_ipv4_mapped() {
        Some(v4)
    } else if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        Some(from(s[6], s[7]))
    } else if s[0] == 0x2002 {
        Some(from(s[1], s[2]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowlist() -> BTreeSet<HostName> {
        ["api.example.com", "files.example.org"]
            .into_iter()
            .map(|h| HostName::new(h).expect("valid"))
            .collect()
    }

    #[test]
    fn accepts_allowlisted_https() {
        let destination = check_url(
            "https://api.example.com/v1/items?x=1#frag",
            &allowlist(),
            false,
        )
        .expect("allowed");
        assert_eq!(destination.host.as_str(), "api.example.com");
        assert_eq!(destination.port, 443);
        assert_eq!(
            destination.url.as_str(),
            "https://api.example.com/v1/items?x=1"
        );
        // Case and default ports are normalized by the URL parser.
        assert!(check_url("HTTPS://API.EXAMPLE.COM:443/", &allowlist(), false).is_ok());
    }

    #[test]
    fn http_only_with_the_dev_flag() {
        assert!(check_url("http://api.example.com/", &allowlist(), false).is_err());
        let destination =
            check_url("http://api.example.com/", &allowlist(), true).expect("dev allows http");
        assert_eq!(destination.port, 80);
    }

    #[test]
    fn refuses_everything_else() {
        for url in [
            "",
            "not a url",
            "ftp://api.example.com/",
            "file:///etc/passwd",
            "gopher://api.example.com/",
            "data:text/plain,hi",
            "https://evil.example.com/",
            "https://example.com/",
            "https://evil.api.example.com/",
            "https://api.example.com.evil.com/",
            "https://api.example.com./",
            "https://api.example.com:8443/",
            "https://user:pass@api.example.com/",
            "https://user@api.example.com/",
            "https://127.0.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://2130706433/",
            "https://0x7f.0.0.1/",
            "https://0177.0.0.1/",
            "https://localhost/",
        ] {
            assert!(
                check_url(url, &allowlist(), true).is_err(),
                "{url:?} should be refused"
            );
        }
    }

    #[test]
    fn classifies_addresses() {
        for public in [
            "93.184.215.14",
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "2a00:1450:4001:80b::200e",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
        ] {
            let ip: IpAddr = public.parse().expect("ip");
            assert!(is_public(ip), "{public} should be public");
        }
        for private in [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.255",
            "192.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "2001:db8::1",
            "2001::1",
            "100::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::127.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00:1::",
            "2002:a9fe:a9fe::1",
        ] {
            let ip: IpAddr = private.parse().expect("ip");
            assert!(!is_public(ip), "{private} should not be public");
        }
    }

    #[test]
    fn resolved_sets_must_be_entirely_public() {
        let public: IpAddr = "93.184.215.14".parse().expect("ip");
        let private: IpAddr = "10.0.0.1".parse().expect("ip");
        assert!(check_resolved(&[public]).is_ok());
        assert!(check_resolved(&[]).is_err());
        assert!(check_resolved(&[public, private]).is_err());
    }
}
