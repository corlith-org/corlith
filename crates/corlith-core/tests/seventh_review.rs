//! Exploit tests for the seventh security review, settings side: what production refuses to
//! start with (X5 `http://` links, X6 over-broad proxies, X7 an undeclared proxy, X12 the
//! throwaway e2e ledger key).

use corlith_core::settings::{Environment, SecretText, Settings};

/// A production configuration that starts: https, a real database, clients declared to
/// connect directly.
fn production() -> Settings {
    let mut settings = Settings::default();
    settings.app.environment = Environment::Production;
    settings.app.base_url = "https://site.example".to_owned();
    settings.database.url = "postgres://u:p@db.internal/site".to_owned();
    settings.http.bind = "0.0.0.0:8080".to_owned();
    settings.http.behind_proxy = Some(false);
    settings
}

fn refused(settings: &Settings, needle: &str) {
    let error = settings
        .validate()
        .expect_err("production must refuse this configuration");
    assert!(
        error.to_string().contains(needle),
        "expected `{needle}` in: {error}"
    );
}

#[test]
fn the_baseline_starts() {
    production()
        .validate()
        .expect("a sound production configuration");
}

/// X5: links that carry reset and sign-up tokens are built from `app.base_url`; production
/// must not mail them over plain http unless the operator says so by name.
#[test]
fn x5_production_refuses_a_plain_http_base_url() {
    let mut settings = production();
    settings.app.base_url = "http://site.example".to_owned();
    refused(&settings, "app.base_url");
    settings.app.allow_insecure_base_url = true;
    settings.validate().expect("the named override is honoured");
    // Development is not affected.
    let mut development = Settings::default();
    development.app.base_url = "http://site.example".to_owned();
    development.validate().expect("development");
}

/// X6: a trusted proxy range that covers the whole address space (or public space wholesale)
/// lets every client choose its own key.
#[test]
fn x6_production_refuses_over_broad_trusted_proxies() {
    for broad in [
        "0.0.0.0/0",
        "::/0",
        "0.0.0.0/1",
        "8.0.0.0/7",
        "2000::/3",
        "203.0.0.0/16",
    ] {
        let mut settings = production();
        settings.http.behind_proxy = None;
        settings.http.trusted_proxies = vec![broad.to_owned()];
        refused(&settings, "http.trusted_proxies");
    }
    // Internal ranges are narrow too since the eighth review (Y3; wider ones need
    // `http.trust_wide_internal_proxy_ranges`, see `eighth_review.rs`).
    for fine in [
        "10.1.0.0/16",
        "fd00:0:0:1::/64",
        "172.16.0.0/16",
        "203.0.113.7",
        "203.0.113.0/24",
        "2001:db8:1::/48",
    ] {
        let mut settings = production();
        settings.http.behind_proxy = None;
        settings.http.trusted_proxies = vec![fine.to_owned()];
        settings
            .validate()
            .unwrap_or_else(|error| panic!("{fine}: {error}"));
    }
    // A provider's published ranges are wider than /24: only with the named setting, and
    // never wider than /8 (IPv4) or /16 (IPv6).
    let mut settings = production();
    settings.http.trusted_proxies = vec!["173.245.48.0/20".to_owned(), "2400:cb00::/32".to_owned()];
    refused(&settings, "http.trust_public_proxy_ranges");
    settings.http.trust_public_proxy_ranges = true;
    settings
        .validate()
        .expect("published provider ranges with the named setting");
    settings.http.trusted_proxies = vec!["0.0.0.0/0".to_owned()];
    refused(&settings, "http.trusted_proxies");
}

/// X7: production on any bind (`0.0.0.0` in a container included) must say whether a proxy
/// is in front: a proxy that adds no header, or a wildcard bind, is not detectable.
#[test]
fn x7_production_requires_a_proxy_decision_on_every_bind() {
    for bind in [
        "0.0.0.0:8080",
        "[::]:8080",
        "198.51.100.4:8080",
        "127.0.0.1:8080",
    ] {
        let mut settings = production();
        settings.http.bind = bind.to_owned();
        settings.http.behind_proxy = None;
        refused(&settings, "http.behind_proxy");
        settings.http.behind_proxy = Some(true);
        refused(&settings, "http.trusted_proxies");
        settings.http.trusted_proxies = vec!["10.0.0.2".to_owned()];
        settings
            .validate()
            .unwrap_or_else(|error| panic!("{bind}: {error}"));
    }
}

/// X12: the throwaway ledger key the e2e stacks published must never authenticate a
/// production ledger, in any letter case or with surrounding blanks.
#[test]
fn x12_production_refuses_the_throwaway_e2e_ledger_key() {
    for placeholder in [
        "e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0",
        "E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0E2E0",
        " e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0 ",
    ] {
        let mut settings = production();
        settings.plugins.ledger_key = Some(SecretText::new(placeholder));
        refused(&settings, "plugins.ledger_key");
    }
    let mut settings = production();
    settings.plugins.ledger_key = Some(SecretText::new(
        "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    ));
    settings.validate().expect("a random key");
    // No compose file publishes a fixed key any more (xtask generates one per run).
    for file in ["compose.e2e.yaml", "compose.e2e.sqlite.yaml"] {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(file),
        )
        .expect("compose file");
        for published in corlith_core::settings::PUBLISHED_TEST_LEDGER_KEYS {
            assert!(
                !text.contains(published),
                "{file} still publishes a ledger key"
            );
        }
    }
}
