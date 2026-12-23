//! Mail and other services through interface 0.3, as a package that wants a token, an address
//! or a host it was not given asks for it.

use serde_json::json;

use super::*;
use crate::bindings::corlith::plugin::outside::Host as _;
use crate::bindings::corlith::plugin::types::HttpRequest;
use crate::host::OutboundResponse;

const CRM: &str = r#"
    id = "crm"
    name = "CRM"
    version = "1.0.0"
    api_version = "0.3"
    capabilities = [
        "mail:send", "uploads", "media:read", "media:write", "connections", "links:results",
        "http:fetch:configured", "http:fetch:pictures.example.com", "config:read",
    ]

    [[connections]]
    name = "sheets"
    title = "Sheets"
    authorize_url = "https://id.example.com/authorize"
    token_url = "https://id.example.com/token"
    hosts = ["api.example.com"]
    scopes = ["sheets.write"]
    client_id = "client_id"
    client_secret = "client_secret"

    [config.client_id]
    type = "string"
    title = "Client id"

    [config.client_secret]
    type = "secret"
    title = "Client secret"

    [config.webhook_host]
    type = "host"
    title = "Host"

    [config.greeting]
    type = "string"
    title = "Greeting"
"#;

const TOKEN: &str = "ya29.very-secret-token";

fn crm() -> Guest {
    let guest = Guest::of(CRM);
    for host in [
        "api.example.com",
        "hooks.example.net",
        "pictures.example.com",
        "evil.example",
    ] {
        guest.host.set_dns(host, &["93.184.216.34"]);
    }
    guest.host.with_services("crm", |memory| {
        memory.outside.tokens.insert("sheets".into(), TOKEN.into());
    });
    guest
}

fn get(url: &str) -> HttpRequest {
    HttpRequest {
        method: "GET".into(),
        url: url.into(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

fn answer(guest: &Guest, url: &str, headers: &[(&str, &str)], body: &[u8]) {
    let headers = headers
        .iter()
        .map(|(name, value)| ((*name).into(), (*value).into()));
    let response = OutboundResponse {
        status: 200,
        headers: headers.collect(),
        body: body.to_vec(),
    };
    guest.host.set_http_response(url, response);
}

const API: &str = "https://api.example.com/v1/rows";

#[tokio::test]
async fn a_token_goes_to_its_hosts_and_never_to_the_package() {
    let guest = crm();
    answer(&guest, API, &[], b"[]");
    let got = import!(guest, connection_fetch("sheets", get(API))).expect("fetched");
    assert_eq!(got.body, b"[]");
    let sent = guest.host.outbound_requests();
    let header = ("authorization".to_owned(), format!("Bearer {TOKEN}"));
    assert_eq!(sent[0].headers, [header]);

    // Not to any other host, however the address is written, nor in the clear.
    for url in [
        "https://evil.example/",
        "https://api.example.com.evil.example/",
        "https://api.example.com@evil.example/",
        "https://pictures.example.com/a.png",
        "https://93.184.216.34/",
        "http://api.example.com/v1/rows",
        "https://api.example.com:8443/v1/rows",
    ] {
        let fetched = import!(guest, connection_fetch("sheets", get(url)));
        assert_eq!(
            fetched.map(|_| ()),
            Err(codes::CAPABILITY_DENIED.into()),
            "{url}"
        );
    }
    for name in ["Authorization", "authorization", "Cookie"] {
        let mut request = get(API);
        request.headers.push((name.into(), "Bearer mine".into()));
        let fetched = import!(guest, connection_fetch("sheets", request));
        assert_eq!(fetched.map(|_| ()), Err(codes::INVALID.into()), "{name}");
    }
    assert_eq!(
        guest.host.outbound_requests().len(),
        1,
        "nothing refused was sent"
    );

    // An answer that repeats it is withheld whole.
    answer(
        &guest,
        API,
        &[],
        format!("{{\"you_sent\":\"{TOKEN}\"}}").as_bytes(),
    );
    let fetched = import!(guest, connection_fetch("sheets", get(API)));
    assert_eq!(fetched.map(|_| ()), Err(codes::UNAVAILABLE.into()));
    answer(&guest, API, &[("x-debug", &format!("Bearer {TOKEN}"))], b"");
    let fetched = import!(guest, connection_fetch("sheets", get(API)));
    assert_eq!(fetched.map(|_| ()), Err(codes::UNAVAILABLE.into()));
}

#[tokio::test]
async fn connections_are_the_manifests() {
    let mut guest = crm();
    let state = import!(guest, connection_state("sheets"));
    assert_eq!(state, Ok("\"connected\"".to_owned()));
    let other = import!(guest, connection_fetch("other", get(API)));
    assert_eq!(other.map(|_| ()), Err(codes::INVALID.into()));
    guest
        .host
        .with_services("crm", |memory| memory.outside.tokens.clear());
    assert_eq!(
        import!(guest, connection_state("sheets")),
        Ok("\"none\"".to_owned())
    );
    let none = import!(guest, connection_fetch("sheets", get(API)));
    assert_eq!(none.map(|_| ()), Err(codes::UNAVAILABLE.into()));
    guest.granted.clear();
    let denied = import!(guest, connection_fetch("sheets", get(API)));
    assert_eq!(denied.map(|_| ()), Err(codes::CAPABILITY_DENIED.into()));
    assert!(guest.host.outbound_requests().is_empty());
}

#[tokio::test]
async fn a_configured_host_is_the_administrators() {
    let guest = crm();
    let hook = "https://hooks.example.net/in";
    let fetch = |setting: &'static str, url: &'static str| (setting, get(url));
    let (setting, request) = fetch("webhook_host", hook);
    let unset = import!(guest, configured_fetch(setting, request));
    assert_eq!(unset.map(|_| ()), Err(codes::UNAVAILABLE.into()));
    guest
        .host
        .set_config("crm", "webhook_host", json!("hooks.example.net"));
    guest
        .host
        .set_config("crm", "greeting", json!("evil.example"));
    answer(&guest, hook, &[], b"ok");
    let (setting, request) = fetch("webhook_host", hook);
    import!(guest, configured_fetch(setting, request)).expect("sent");
    let (setting, request) = fetch("webhook_host", "https://evil.example/");
    let elsewhere = import!(guest, configured_fetch(setting, request));
    assert_eq!(elsewhere.map(|_| ()), Err(codes::CAPABILITY_DENIED.into()));
    // A setting of another type may hold a visitor's or the package's own text.
    let (setting, request) = fetch("greeting", "https://evil.example/");
    let greeting = import!(guest, configured_fetch(setting, request));
    assert_eq!(greeting.map(|_| ()), Err(codes::INVALID.into()));
    // A name that leads into the server's own network is refused, whoever typed it.
    guest.host.set_dns("hooks.example.net", &["10.0.0.5"]);
    let (setting, request) = fetch("webhook_host", hook);
    let inside = import!(guest, configured_fetch(setting, request));
    assert_eq!(inside.map(|_| ()), Err(codes::CAPABILITY_DENIED.into()));
    assert_eq!(guest.host.outbound_requests().len(), 1);
}

#[tokio::test]
async fn remote_pictures_go_through_every_check() {
    let mut guest = crm();
    let url = "https://pictures.example.com/a.png";
    let file = r#"{"name":"a.png"}"#;
    answer(&guest, url, &[], b"\x89PNG\r\n\x1a\nrest");
    import!(guest, media_import(url, file)).expect("imported");
    for body in [&b"<svg onload=alert(1)>"[..], b"<!doctype html>", b""] {
        answer(&guest, url, &[], body);
        let saved = import!(guest, media_import(url, file));
        assert_eq!(saved, Err(codes::INVALID.into()));
    }
    let missing = import!(
        guest,
        media_import("https://pictures.example.com/b.png", file)
    );
    assert_eq!(missing, Err(codes::UNAVAILABLE.into()));
    let elsewhere = import!(guest, media_import("https://evil.example/a.png", file));
    assert_eq!(elsewhere, Err(codes::CAPABILITY_DENIED.into()));
    guest.granted.retain(|held| *held != Capability::MediaWrite);
    let unwritten = import!(guest, media_import(url, file));
    assert_eq!(unwritten, Err(codes::CAPABILITY_DENIED.into()));
}

#[tokio::test]
async fn messages_go_only_where_they_may() {
    let mut guest = crm();
    let mail = json!({"to": "", "subject": "New", "body": [{"type": "text", "text": "x"}]});
    let deliver = |change: Value| {
        let mut delivery = json!({"recipient": {"to": "role", "name": "editor"}, "mail": mail});
        for (key, value) in change.as_object().expect("fields") {
            delivery[key] = value.clone();
        }
        delivery.to_string()
    };
    let id = import!(guest, mail_deliver(deliver(json!({})))).expect("sent");
    assert!(
        !id.contains('@') && !id.contains("editor"),
        "says nothing of who gets it: {id}"
    );
    for bad in [
        json!({"cc": ["a@example.org"]}),
        json!({"recipient": {"to": "address", "address": "a@example.org\nBcc: b@example.org"}}),
        json!({"recipient": {"to": "everyone"}}),
        json!({"html": "<b>x</b>"}),
        json!({"mail": {"to": "", "subject": "x", "bulk": true, "unsubscribe": "nowhere",
                        "body": [{"type": "text", "text": "x"}]}}),
    ] {
        let sent = import!(guest, mail_deliver(deliver(bad.clone())));
        assert_eq!(sent, Err(codes::INVALID.into()), "{bad}");
    }
    let all = guest.granted.clone();
    for (capability, from) in [("uploads", "upload"), ("media:read", "media")] {
        let missing: Capability = capability.parse().expect("valid");
        guest.granted = all
            .iter()
            .filter(|held| **held != missing)
            .cloned()
            .collect();
        let attached = json!({"attachments": [{"from": from, "id": "1", "name": "a.pdf"}]});
        let sent = import!(guest, mail_deliver(deliver(attached)));
        assert_eq!(sent, Err(codes::CAPABILITY_DENIED.into()), "{from}");
    }
}

#[tokio::test]
async fn the_senders_are_told_to_who_may_send() {
    let mut guest = crm();
    guest.host.with_services("crm", |memory| {
        memory.outside.senders = vec!["site@example.org".into()];
    });
    let told = import!(guest, mail_senders()).expect("told");
    assert_eq!(told, r#"["site@example.org"]"#);
    guest.granted.retain(|held| *held != Capability::MailSend);
    let refused = import!(guest, mail_senders());
    assert_eq!(refused, Err(codes::CAPABILITY_DENIED.into()));
}

#[tokio::test]
async fn links_are_checked_by_item_never_by_address() {
    let guest = crm();
    import!(guest, links_query(r#"{"broken":true}"#)).expect("answered");
    import!(guest, links_recheck("content", "1")).expect("noted");
    let address = import!(
        guest,
        links_query(r#"{"address":"https://evil.example/?data"}"#)
    );
    assert_eq!(address, Err(codes::INVALID.into()));
    let as_id = import!(guest, links_recheck("https://evil.example", "1"));
    assert!(as_id.is_err());
    assert!(import!(guest, links_recheck("card", "1")).is_err());
    for width in [0_u32, 15, 2049] {
        assert_eq!(
            import!(guest, media_read("1", width)),
            Err(codes::INVALID.into())
        );
    }
}
