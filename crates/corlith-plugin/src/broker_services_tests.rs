//! The imports of interface 0.3 as a hostile guest would call them: directly on the broker's
//! state, so every gate is exercised without building a component.

use std::sync::Arc;
use std::time::{Duration, Instant};

use corlith_core::Identifier;
use serde_json::{Value, json};
use wasmtime::Store;

use super::codes;
use crate::bindings::corlith::plugin::host::Host as _;
use crate::bindings::corlith::plugin::types::PluginError;
use crate::capability::Capability;
use crate::limits::Limits;
use crate::manifest::Manifest;
use crate::runtime::{CallContext, CallState, Runtime};
use crate::scope::Origin;
use crate::services::{AccountLinked, Meta};
use crate::testing::MemoryHost;

const MANIFEST: &str = r#"
    id = "shop"
    name = "Shop"
    version = "1.0.0"
    api_version = "0.3"
    capabilities = [
        "records", "mail:send", "jobs", "media:read", "media:write", "content:meta",
        "accounts:sign_in", "accounts:roles", "redirect:id.example.com", "config:read", "kv",
    ]

    [records.orders]
    indexes = { email = "text", total = "integer" }
    unique = ["email"]

    [[routes]]
    method = "POST"
    path = "unsubscribe/{token}"
    audience = "public"

    [[routes]]
    method = "GET"
    path = "signed-in"
    audience = "public"

    [[routes]]
    method = "GET"
    path = "admin-only"
    permission = "content.view"

    [[routes]]
    method = "POST"
    path = "hook"
    audience = "public"
    webhook = true

    [config.grantable_roles]
    type = "list"
    title = "Roles"

    [config.client_secret]
    type = "secret"
    title = "Client secret"

    [config.colour]
    type = "string"
    title = "Colour"
"#;

struct Guest {
    host: MemoryHost,
    runtime: Arc<Runtime>,
    manifest: Manifest,
    granted: Vec<Capability>,
    limits: Limits,
    is_request: bool,
    origin: Origin,
}

impl Guest {
    fn new() -> Self {
        Self::of(MANIFEST)
    }

    fn of(manifest: &str) -> Self {
        let manifest = Manifest::parse(manifest.as_bytes()).expect("manifest");
        Self {
            host: MemoryHost::new(),
            runtime: Runtime::shared().expect("runtime"),
            granted: manifest.capabilities.clone(),
            manifest,
            limits: Limits::default(),
            is_request: true,
            origin: Origin::default(),
        }
    }

    /// The state of one call.
    fn call(&self) -> Store<CallState> {
        let context = CallContext {
            seat: None,
            plugin: self.manifest.id.clone(),
            granted: Arc::new(self.granted.iter().cloned().collect()),
            host: Arc::new(self.host.clone()),
            limits: self.limits,
            declared: Arc::new(self.manifest.declared()),
            origin: self.origin.clone(),
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        self.runtime
            .new_store(context, deadline, self.is_request)
            .expect("store")
    }

    fn operations(&self) -> Vec<String> {
        let calls = self.host.calls();
        calls.into_iter().map(|call| call.operation).collect()
    }
}

/// One import, called as the guest calls it: the outcome or the error code.
macro_rules! import {
    ($guest:expr, $import:ident($($argument:expr),*)) => {
        $guest
            .call()
            .data_mut()
            .$import($($argument.into()),*)
            .await
            .expect("no trap")
            .map_err(|error: PluginError| error.code)
    };
}

#[path = "broker_content_tests.rs"]
mod content;
#[path = "broker_outside_tests.rs"]
mod outside;
#[path = "broker_packages_tests.rs"]
mod packages;
#[path = "broker_visitors_tests.rs"]
mod visitors;

fn mail(change: impl FnOnce(&mut Value)) -> String {
    let mut mail = json!({
        "to": "ann@example.com",
        "subject": "Your order",
        "body": [{"type": "text", "text": "Thank you"}],
    });
    change(&mut mail);
    mail.to_string()
}

fn begin(change: impl FnOnce(&mut Value)) -> String {
    let mut step = json!({
        "step": "begin",
        "issuer": "id.example.com",
        "client_id": "corlith",
        "secret_setting": "client_secret",
        "callback": "signed-in",
    });
    change(&mut step);
    step.to_string()
}

#[tokio::test]
async fn no_import_works_without_its_capability() {
    let mut guest = Guest::new();
    // Everything else granted: no capability stands in for another.
    let all = guest.granted.clone();
    macro_rules! denied {
        ($capability:literal: $($import:ident($($argument:expr),*)),+ $(,)?) => {
            let missing: Capability = $capability.parse().expect("valid");
            guest.granted = all.iter().filter(|held| **held != missing).cloned().collect();
            $(
                assert_eq!(
                    import!(guest, $import($($argument),*)).err().as_deref(),
                    Some(codes::CAPABILITY_DENIED),
                    stringify!($import)
                );
            )+
        };
    }
    denied!("records":
        records_put("orders", "1", "{}", None),
        records_get("orders", "1"),
        records_delete("orders", "1", None),
        records_query("orders", "{}"),
        records_aggregate("orders", "{}"),
        records_increment("orders", "1", "{}"),
        records_batch("[]"),
    );
    denied!("mail:send": mail_send(mail(|_| ())));
    denied!("jobs": job_enqueue("a", "{}", "{}"), job_cancel("a"));
    denied!("media:read": media_get("1"), media_query("{}"));
    denied!("media:write": media_save("{}", b"x"), media_update("1", "{}"));
    denied!("content:meta": meta_get("content", "1"), meta_set("content", "1", "{}"));
    denied!("accounts:sign_in": account_link(begin(|_| ())));
    denied!("accounts:roles":
        account_grant("1", "member", "2027-01-01T00:00:00Z"),
        account_revoke("1", "member"),
    );
    assert!(guest.host.calls().is_empty(), "nothing reached the host");
}

/// PostgreSQL would refuse it with an error of the database, the others keep it.
#[tokio::test]
async fn a_zero_byte_is_refused_before_the_database() {
    let guest = Guest::new();
    assert_eq!(
        import!(guest, kv_set("a", "one\0two")),
        Err(codes::INVALID.into())
    );
    assert!(guest.host.calls().is_empty(), "nothing reached the host");
    assert_eq!(import!(guest, kv_set("a", "one\ntwo")), Ok(()));
}

#[tokio::test]
async fn records_work_within_the_declaration_only() {
    let guest = Guest::new();
    let ann = r#"{"email":"ann@example.com","total":5}"#;
    assert_eq!(import!(guest, records_put("orders", "1", ann, None)), Ok(1));
    let again = import!(guest, records_put("orders", "1", ann, Some(0)));
    assert_eq!(again, Err(codes::CONFLICT.into()), "it exists");
    let same_email = import!(guest, records_put("orders", "2", ann, None));
    assert_eq!(same_email, Err(codes::CONFLICT.into()), "unique");
    let more = r#"{"field":"total","by":-5,"floor":0}"#;
    assert_eq!(
        import!(guest, records_increment("orders", "1", more)),
        Ok(0)
    );
    let below = import!(guest, records_increment("orders", "1", more));
    assert_eq!(below, Err(codes::CONFLICT.into()));
    let page = import!(guest, records_query("orders", "{}")).expect("page");
    assert!(page.contains("ann@example.com"), "{page}");
    let groups = import!(
        guest,
        records_aggregate(
            "orders",
            serde_json::to_string(&crate::records::Aggregate::count()).expect("json")
        )
    );
    assert!(groups.expect("groups").contains("count"));
    assert_eq!(
        import!(guest, records_delete("orders", "1", None)),
        Ok(true)
    );
    assert_eq!(import!(guest, records_get("orders", "1")), Ok(None));

    let reached = guest.host.calls().len();
    for (what, outcome) in [
        (
            "undeclared",
            import!(guest, records_put("customers", "1", "{}", None)).err(),
        ),
        (
            "another plugin's",
            import!(guest, records_get("other/orders", "1")).err(),
        ),
        (
            "undeclared delete",
            import!(guest, records_delete("Orders", "1", None)).err(),
        ),
        (
            "undeclared query",
            import!(guest, records_query("", "{}")).err(),
        ),
        (
            "not JSON",
            import!(guest, records_put("orders", "1", "{", None)).err(),
        ),
        (
            "not an object",
            import!(guest, records_put("orders", "1", "[]", None)).err(),
        ),
        (
            "wrong type",
            import!(guest, records_put("orders", "1", r#"{"total":"5"}"#, None)).err(),
        ),
        (
            "empty id",
            import!(guest, records_put("orders", "", "{}", None)).err(),
        ),
        (
            "control id",
            import!(guest, records_get("orders", "a\nb")).err(),
        ),
        (
            "unknown key",
            import!(guest, records_query("orders", r#"{"sql":"1"}"#)).err(),
        ),
        (
            "unindexed",
            import!(
                guest,
                records_increment("orders", "1", r#"{"field":"secret","by":1}"#)
            )
            .err(),
        ),
    ] {
        assert_eq!(outcome.as_deref(), Some(codes::INVALID), "{what}");
    }
    assert_eq!(
        guest.host.calls().len(),
        reached,
        "no refused call reached the host"
    );
}

#[tokio::test]
async fn payloads_and_results_are_bounded() {
    let mut guest = Guest::new();
    guest.limits.max_payload_bytes = 200;
    let long = format!("{{\"a\":\"{}\"}}", "x".repeat(200));
    let put = import!(guest, records_put("orders", "1", long, None));
    assert_eq!(put, Err(codes::TOO_LARGE.into()));
    for id in ["1", "2", "3"] {
        let record = format!("{{\"note\":\"{}\"}}", "x".repeat(80));
        import!(guest, records_put("orders", id, record, None)).expect("fits");
    }
    let page = import!(guest, records_query("orders", "{}"));
    assert_eq!(page, Err(codes::TOO_LARGE.into()));
}

#[tokio::test]
async fn mail_is_checked_and_bulk_names_a_public_route() {
    let guest = Guest::new();
    import!(guest, mail_send(mail(|_| ()))).expect("queued");
    let bulk = |route: Value| {
        mail(|mail| {
            mail["bulk"] = json!(true);
            mail["unsubscribe"] = route;
        })
    };
    import!(guest, mail_send(bulk(json!("unsubscribe/abc")))).expect("queued");
    assert_eq!(guest.operations().len(), 2);
    for bad in [
        bulk(Value::Null),
        bulk(json!("nothing")),
        bulk(json!("signed-in")),
        bulk(json!("hook")),
        bulk(json!("admin-only")),
        bulk(json!("/admin/logout")),
        bulk(json!("https://evil.example/")),
        mail(|mail| mail["to"] = json!("a@example.com, b@example.com")),
        mail(|mail| mail["to"] = json!("a@example.com\r\nBcc: b@example.com")),
        mail(|mail| mail["subject"] = json!("Hi\r\nBcc: b@example.com")),
        mail(|mail| mail["from"] = json!("ceo@example.com")),
        mail(|mail| mail["body"] = json!([{"type": "html", "html": "<b>"}])),
        mail(|mail| mail["body"] = json!([])),
    ] {
        let sent = import!(guest, mail_send(bad.clone()));
        assert_eq!(sent, Err(codes::INVALID.into()), "{bad}");
    }
    assert_eq!(guest.operations().len(), 2, "no refused message was queued");
    // A quota tells the plugin, the suppression list does not.
    guest.host.with_services("shop", |memory| {
        memory.suppressed.push("ann@example.com".into());
    });
    import!(guest, mail_send(mail(|_| ()))).expect("as if it were sent");
    guest
        .host
        .with_services("shop", |memory| memory.mail_quota = Some(0));
    let sent = import!(guest, mail_send(mail(|_| ())));
    assert_eq!(sent, Err(codes::LIMIT.into()));
}

#[tokio::test]
async fn jobs_are_checked() {
    let guest = Guest::new();
    import!(guest, job_enqueue("tidy", "{}", r#"{"key":"k"}"#)).expect("queued");
    assert_eq!(import!(guest, job_cancel("k")), Ok(true));
    assert_eq!(import!(guest, job_cancel("k")), Ok(false));
    for (name, payload, options) in [
        ("Tidy!", "{}", "{}"),
        ("tidy", "{", "{}"),
        ("tidy", "{}", r#"{"as_user":"1"}"#),
        ("tidy", "{}", r#"{"delay_secs":99999999999}"#),
        ("tidy", "{}", r#"{"max_attempts":0}"#),
        ("tidy", "{}", r#"{"key":""}"#),
    ] {
        let queued = import!(guest, job_enqueue(name, payload, options));
        assert_eq!(
            queued,
            Err(codes::INVALID.into()),
            "{name} {payload} {options}"
        );
    }
    assert_eq!(import!(guest, job_cancel("")), Err(codes::INVALID.into()));
}

#[tokio::test]
async fn media_and_metadata_are_checked() {
    let guest = Guest::new();
    let saved = import!(guest, media_save(r#"{"name":"a.png"}"#, b"\x89PNG")).expect("saved");
    let id = serde_json::from_str::<Value>(&saved).expect("json")["id"].clone();
    let id = id.as_str().expect("id");
    assert!(import!(guest, media_get(id)).expect("ok").is_some());
    import!(guest, media_query("{}")).expect("page");
    import!(guest, media_update(id, r#"{"alt":"A"}"#)).expect("updated");
    for (name, bytes) in [
        (r#"{"name":"../a.png"}"#, &b"\x89PNG"[..]),
        (
            r#"{"name":"a.png","url":"https://evil.example"}"#,
            b"\x89PNG",
        ),
        (r#"{"name":"a.png"}"#, b""),
    ] {
        let saved = import!(guest, media_save(name, bytes));
        assert_eq!(saved, Err(codes::INVALID.into()), "{name}");
    }
    assert_eq!(import!(guest, media_get("")), Err(codes::INVALID.into()));

    guest.host.with_services("shop", |memory| {
        let item = ("content".to_owned(), "1".to_owned());
        memory.meta.insert(item, Meta::default());
    });
    import!(guest, meta_set("content", "1", r#"{"noindex":true}"#)).expect("set");
    assert!(
        import!(guest, meta_get("content", "1"))
            .expect("ok")
            .is_some()
    );
    for patch in [
        r#"{"address":"https://evil.example/"}"#,
        r#"{"owner":"1"}"#,
        "1",
    ] {
        let set = import!(guest, meta_set("content", "1", patch));
        assert_eq!(set, Err(codes::INVALID.into()), "{patch}");
    }
    let bad_type = import!(guest, meta_get("Content Type", "1"));
    assert_eq!(bad_type, Err(codes::INVALID.into()));
    // Account cards are closed to plugins here too.
    let card = import!(guest, meta_get("card", "1"));
    assert_eq!(card, Err(codes::CAPABILITY_DENIED.into()));
    let card = import!(guest, meta_set("card", "1", "{}"));
    assert_eq!(card, Err(codes::CAPABILITY_DENIED.into()));
}

#[tokio::test]
async fn signing_in_uses_only_what_the_plugin_declared() {
    let mut guest = Guest::new();
    guest.host.with_services("shop", |memory| {
        memory.sign_in = Some(AccountLinked::Redirect {
            location: "https://id.example.com/authorize".into(),
        });
    });
    import!(guest, account_link(begin(|_| ()))).expect("begins");
    let reached = guest.host.calls().len();
    for (what, step, code) in [
        (
            "another provider",
            begin(|s| s["issuer"] = json!("evil.example.com")),
            codes::CAPABILITY_DENIED,
        ),
        (
            "an address",
            begin(|s| s["issuer"] = json!("https://id.example.com")),
            codes::INVALID,
        ),
        (
            "a plain setting",
            begin(|s| s["secret_setting"] = json!("colour")),
            codes::INVALID,
        ),
        (
            "no such setting",
            begin(|s| s["secret_setting"] = json!("mail.password")),
            codes::INVALID,
        ),
        (
            "an admin route",
            begin(|s| s["callback"] = json!("admin-only")),
            codes::INVALID,
        ),
        (
            "a POST route",
            begin(|s| s["callback"] = json!("unsubscribe/x")),
            codes::INVALID,
        ),
        (
            "another site",
            begin(|s| s["callback"] = json!("https://evil.example/")),
            codes::INVALID,
        ),
        (
            "an open redirect",
            begin(|s| s["return_to"] = json!("//evil.example")),
            codes::INVALID,
        ),
        (
            "an identity of its own",
            r#"{"step":"finish","state":"s","code":"c","email":"admin@example.com"}"#.into(),
            codes::INVALID,
        ),
        (
            "an empty state",
            r#"{"step":"finish","state":"","code":"c"}"#.into(),
            codes::INVALID,
        ),
    ] {
        assert_eq!(
            import!(guest, account_link(step)),
            Err(code.into()),
            "{what}"
        );
    }
    // A job or a hook has no visitor to sign in.
    guest.is_request = false;
    let step = import!(guest, account_link(begin(|_| ())));
    assert_eq!(step, Err(codes::CAPABILITY_DENIED.into()));
    assert_eq!(
        guest.host.calls().len(),
        reached,
        "nothing refused reached the host"
    );
}

#[tokio::test]
async fn only_roles_an_administrator_listed_are_given() {
    let guest = Guest::new();
    let until = "2027-01-01T00:00:00Z";
    let grant = import!(guest, account_grant("7", "member", until));
    assert_eq!(
        grant,
        Err(codes::CAPABILITY_DENIED.into()),
        "nothing is listed"
    );
    guest
        .host
        .set_config("shop", "grantable_roles", json!(["member"]));
    import!(guest, account_grant("7", "member", until)).expect("listed");
    let other = import!(guest, account_grant("7", "administrator", until));
    assert_eq!(other, Err(codes::CAPABILITY_DENIED.into()));
    for bad in ["", "never", "2027-01-01", "2027-02-30T00:00:00Z"] {
        let grant = import!(guest, account_grant("7", "member", bad));
        assert_eq!(grant, Err(codes::INVALID.into()), "{bad:?}");
    }
    // Taken off the list: no new grants, but what it gave it can take back.
    guest.host.set_config("shop", "grantable_roles", json!([]));
    let grant = import!(guest, account_grant("7", "member", until));
    assert_eq!(grant, Err(codes::CAPABILITY_DENIED.into()));
    assert_eq!(import!(guest, account_revoke("7", "member")), Ok(true));
    // A list of the wrong shape lists nothing.
    guest
        .host
        .set_config("shop", "grantable_roles", json!("member"));
    let grant = import!(guest, account_grant("7", "member", until));
    assert_eq!(grant, Err(codes::CAPABILITY_DENIED.into()));
}

/// A host without the services answers `unavailable`, and never says why.
#[tokio::test]
async fn failures_of_the_host_stay_in_its_log() {
    struct Bare;
    impl crate::RecordsService for Bare {}
    let error = crate::RecordsService::get(&Bare, &Identifier::new("shop").expect("id"), "a", "1")
        .await
        .expect_err("no such service");
    let plugin = Identifier::new("shop").expect("id");
    let secret = crate::services::ServiceError::unavailable("password=hunter2 at /srv/db");
    for error in [error, secret] {
        let shown = super::from_service_error(&plugin, error);
        assert_eq!(shown.code, codes::UNAVAILABLE);
        assert_eq!(shown.message, "the host service is unavailable");
    }
}
