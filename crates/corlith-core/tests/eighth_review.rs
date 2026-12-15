//! Exploit tests for the eighth security review, settings side (Y3): an internal trusted-proxy
//! range so wide that every host inside it (another tenant, another pod) can choose its own
//! client address is refused unless the operator accepts that by name.

use corlith_core::settings::Settings;

fn with_proxies(proxies: &[&str]) -> Settings {
    let mut settings = Settings::default();
    settings.http.trusted_proxies = proxies.iter().map(|entry| (*entry).to_owned()).collect();
    settings
}

/// Y3: `10.0.0.0/8`, `172.16.0.0/12`, `fc00::/7` and the like are refused by default (in every
/// environment, as the other proxy checks are): name the proxies' own addresses or a narrow
/// network.
#[test]
fn y3_wide_internal_proxy_ranges_need_an_explicit_setting() {
    for wide in [
        "10.0.0.0/8",
        "10.0.0.0/15",
        "172.16.0.0/12",
        "172.24.0.0/13",
        "fc00::/7",
        "fd00::/8",
        "fd00::/48",
        "fe80::/10",
    ] {
        let error = with_proxies(&[wide])
            .validate()
            .expect_err("a wide internal range is refused by default");
        let message = error.to_string();
        assert!(
            message.contains("http.trusted_proxies") && message.contains(wide),
            "Y3: `{wide}`: {message}"
        );
        assert!(
            message.contains("http.trust_wide_internal_proxy_ranges"),
            "the way out is named: {message}"
        );
        let mut accepted = with_proxies(&[wide]);
        accepted.http.trust_wide_internal_proxy_ranges = true;
        accepted
            .validate()
            .expect("accepted when the operator says so by name");
    }
    // Narrow internal networks and single addresses stay accepted.
    for narrow in [
        "10.0.0.5",
        "10.1.0.0/16",
        "172.16.4.0/24",
        "192.168.1.0/24",
        "127.0.0.0/8",
        "::1",
        "fd00:0:0:12::/64",
        "fd12:3456:789a::/56",
        "169.254.0.0/16",
    ] {
        with_proxies(&[narrow])
            .validate()
            .unwrap_or_else(|error| panic!("`{narrow}` is narrow enough: {error}"));
    }
    // The opt-in never reaches public space: X6's limits still apply.
    let mut public = with_proxies(&["8.0.0.0/7"]);
    public.http.trust_wide_internal_proxy_ranges = true;
    assert!(public.validate().is_err());
}
