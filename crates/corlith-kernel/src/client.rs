//! The client address of a request, for rate limits.
//!
//! By default it is the socket peer, and `X-Forwarded-For` is ignored: anyone can send that
//! header. Only when the peer is one of the configured `http.trusted_proxies` is the header
//! read, from the right (the hop the trusted proxy itself appended) leftwards, skipping
//! further trusted proxies; the first hop that is not a trusted proxy is the client. Hops
//! to its left were written by the client and are never believed. When every hop is a
//! trusted address, the client is the hop the trusted peer appended (the right-most), never
//! the left-most, which a client inside a trusted range could have written. A malformed hop stops
//! the walk at the last address known to be real (the proxy that relayed it), so a bad
//! header can only make requests count against that proxy, never against someone else.

use std::net::{IpAddr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap};
use corlith_core::settings::IpNetwork;

use crate::context::AppContext;

/// The `X-Forwarded-For` header.
pub const FORWARDED_FOR: &str = "x-forwarded-for";

/// The client address given the socket `peer`, the request `headers` and the `trusted`
/// proxies (see the module documentation).
pub fn client_ip(trusted: &[IpNetwork], peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    let is_trusted = |ip: IpAddr| trusted.iter().any(|network| network.contains(ip));
    let peer = peer.to_canonical();
    if !is_trusted(peer) {
        return peer;
    }
    // Several header lines form one list, in order. A line is decoded byte by byte, so
    // a non-ASCII byte spoils only its own hop: the hops a trusted proxy appended to the
    // right of it are still read (second review M4).
    let lines: Vec<String> = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
        .collect();
    let hops: Vec<&str> = lines
        .iter()
        .flat_map(|line| line.split(','))
        .map(str::trim)
        .collect();
    // The right-most hop was appended by the trusted peer itself, so it is real; hops further
    // left are real only while each one to their right is a trusted proxy.
    let mut appended = None;
    for hop in hops.into_iter().rev() {
        match parse_hop(hop) {
            Some(ip) if !is_trusted(ip) => return ip,
            Some(ip) => {
                appended.get_or_insert(ip);
            }
            None => break,
        }
    }
    // Every hop is a trusted address (or the walk stopped at a malformed one): the left-most
    // hop may have been written by a client that is itself inside a trusted range, so it is not
    // believed (seventh review X6). The client is the hop the trusted peer appended, or the
    // peer itself when there is none.
    appended.unwrap_or(peer)
}

/// One `X-Forwarded-For` entry: an address, optionally `[v6]:port` or `v4:port`.
fn parse_hop(hop: &str) -> Option<IpAddr> {
    if let Ok(ip) = hop.parse::<IpAddr>() {
        return Some(ip.to_canonical());
    }
    hop.parse::<SocketAddr>()
        .ok()
        .map(|address| address.ip().to_canonical())
}

/// The `Forwarded` header (RFC 7239).
pub const FORWARDED: &str = "forwarded";

/// Why requests that come through a proxy nobody configured are a problem.
pub const UNCONFIGURED_PROXY_MESSAGE: &str = "requests arrive from a private or loopback address \
     carrying X-Forwarded-For or Forwarded, but no http.trusted_proxies are set: the application is \
     behind a reverse proxy it does not know, so every visitor shares one client address and one \
     visitor can use up the per-client limits (sign-in throttling, mail budgets) for everyone. Set \
     http.trusted_proxies to the proxy's address or network.";

/// Whether a request looks like it came through a reverse proxy the settings do not name: no
/// trusted proxies, a peer on a loopback, private or link-local address, and a forwarding header.
pub fn through_unknown_proxy(trusted: &[IpNetwork], peer: IpAddr, headers: &HeaderMap) -> bool {
    trusted.is_empty()
        && (headers.contains_key(FORWARDED_FOR) || headers.contains_key(FORWARDED))
        && corlith_core::settings::is_internal_address(peer)
}

/// Middleware: remember (and log once) that requests come through an unconfigured proxy.
pub async fn watch_proxy(
    axum::extract::State(ctx): axum::extract::State<AppContext>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if let Some(ConnectInfo(peer)) = request.extensions().get::<ConnectInfo<SocketAddr>>()
        && through_unknown_proxy(
            &ctx.settings.http.trusted_proxy_networks(),
            peer.ip(),
            request.headers(),
        )
    {
        ctx.warnings.note(
            crate::warnings::UNCONFIGURED_PROXY,
            UNCONFIGURED_PROXY_MESSAGE,
        );
    }
    next.run(request).await
}

/// Whether a trusted proxy handed this request on: only then does a header it adds (a country)
/// say anything.
pub(crate) fn from_proxy(ctx: &AppContext, extensions: &Extensions) -> bool {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|ConnectInfo(peer)| {
            ctx.settings
                .http
                .trusted_proxy_networks()
                .iter()
                .any(|network| network.contains(peer.ip()))
        })
}

/// The client address of a request served by the application (`None` without connection
/// information, as in tests that call the router directly).
pub fn request_client_ip(
    ctx: &AppContext,
    extensions: &Extensions,
    headers: &HeaderMap,
) -> Option<IpAddr> {
    let ConnectInfo(peer) = extensions.get::<ConnectInfo<SocketAddr>>()?;
    Some(client_ip(
        &ctx.settings.http.trusted_proxy_networks(),
        peer.ip(),
        headers,
    ))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("address")
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(FORWARDED_FOR, HeaderValue::from_str(value).expect("header"));
        }
        headers
    }

    fn proxies(entries: &[&str]) -> Vec<IpNetwork> {
        entries
            .iter()
            .map(|entry| IpNetwork::parse(entry).expect("network"))
            .collect()
    }

    /// Second review M4: a client-written non-ASCII byte must not make the proxy's own
    /// appended hop unreadable (charging the client's failures to the proxy).
    #[test]
    fn m4_a_non_ascii_hop_spoils_only_itself() {
        let trusted = proxies(&["10.0.0.1"]);
        let mut headers = HeaderMap::new();
        headers.append(
            FORWARDED_FOR,
            HeaderValue::from_bytes(b"\xff, 198.51.100.7").expect("obs-text is allowed"),
        );
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.1"), &headers),
            ip("198.51.100.7")
        );
        // The bad hop itself still stops the walk: nothing to its left is believed.
        let mut headers = HeaderMap::new();
        headers.append(
            FORWARDED_FOR,
            HeaderValue::from_bytes(b"203.0.113.5, \xff").expect("obs-text"),
        );
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.1"), &headers),
            ip("10.0.0.1")
        );
    }

    #[test]
    fn the_header_is_ignored_unless_the_peer_is_a_trusted_proxy() {
        let spoofed = headers(&["198.51.100.7"]);
        assert_eq!(
            client_ip(&[], ip("203.0.113.9"), &spoofed),
            ip("203.0.113.9")
        );
        // A trusted list does not make an untrusted peer's header believable.
        let trusted = proxies(&["10.0.0.0/8"]);
        assert_eq!(
            client_ip(&trusted, ip("203.0.113.9"), &spoofed),
            ip("203.0.113.9")
        );
        // Even a peer on loopback is not trusted unless listed.
        assert_eq!(client_ip(&[], ip("127.0.0.1"), &spoofed), ip("127.0.0.1"));
    }

    #[test]
    fn the_right_most_untrusted_hop_is_the_client() {
        let trusted = proxies(&["10.0.0.0/8", "fd00::/8"]);
        // The client sent its own (forged) header; the proxy appended the real address.
        let forged = headers(&["1.1.1.1, 198.51.100.7"]);
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.2"), &forged),
            ip("198.51.100.7")
        );
        // Chains of trusted proxies are skipped, across header lines too.
        let chain = headers(&["1.1.1.1, 198.51.100.7", "10.1.1.1", "fd00::5"]);
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.2"), &chain),
            ip("198.51.100.7")
        );
        assert_eq!(
            client_ip(
                &trusted,
                ip("::ffff:10.0.0.2"),
                &headers(&["[2001:db8::1]:4711"])
            ),
            ip("2001:db8::1")
        );
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.2"), &headers(&["198.51.100.7:80"])),
            ip("198.51.100.7")
        );
    }

    #[test]
    fn missing_or_malformed_hops_fall_back_to_the_last_real_address() {
        let trusted = proxies(&["10.0.0.0/8"]);
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.2"), &HeaderMap::new()),
            ip("10.0.0.2")
        );
        assert_eq!(
            client_ip(
                &trusted,
                ip("10.0.0.2"),
                &headers(&["198.51.100.7, garbage"])
            ),
            ip("10.0.0.2")
        );
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.2"), &headers(&["garbage, 10.0.0.3"])),
            ip("10.0.0.3")
        );
        // Only trusted hops: the one the trusted peer appended, never the left-most, which a
        // client inside a trusted range may have written itself (seventh review X6).
        assert_eq!(
            client_ip(&trusted, ip("10.0.0.2"), &headers(&["10.0.0.4, 10.0.0.3"])),
            ip("10.0.0.3")
        );
        assert_eq!(
            client_ip(
                &trusted,
                ip("10.0.0.2"),
                &headers(&["10.9.9.9", "10.8.0.5"])
            ),
            ip("10.8.0.5")
        );
    }
}
