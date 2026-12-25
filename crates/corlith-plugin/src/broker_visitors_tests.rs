//! Public pages through interface 0.3, as a package that wants to know, keep or change more
//! than it may asks for it.

use serde_json::json;

use super::*;
use crate::bindings::corlith::plugin::visitors::Host as _;
use crate::scope::RequestScope;
use crate::visitors::Contact;

const FORMS: &str = r#"
    id = "forms"
    name = "Forms"
    version = "1.0.0"
    api_version = "0.3"
    guest_scope = "cart"
    capabilities = [
        "uploads", "media:write", "media:read", "client:signals", "client:address",
        "visitor:contact", "visitor:guest", "visitor:returning", "files:grant", "consent",
        "site:gate", "redirects:rules", "links:short", "site:files", "cards:visible",
        "sitemap:pages",
    ]

    [dependencies]
    cart = "^1.0"

    [config.blocked]
    type = "list"
    title = "Blocked addresses"

    [config.greeting]
    type = "string"
    title = "Greeting"

    [config.code]
    type = "secret"
    title = "Password"
"#;

fn forms(scope: Option<RequestScope>) -> Guest {
    let mut guest = Guest::of(FORMS);
    guest.origin.scope = scope.map(Arc::new);
    guest
}

fn visitor(changes: bool) -> Option<RequestScope> {
    Some(RequestScope {
        account: Some("7".into()),
        changes,
        ..RequestScope::default()
    })
}

fn administrator(changes: bool) -> Option<RequestScope> {
    visitor(changes).map(|scope| RequestScope {
        admin: true,
        ..scope
    })
}

fn denied<T: std::fmt::Debug>(what: &str, outcome: Result<T, String>) {
    assert_eq!(outcome.expect_err(what), codes::CAPABILITY_DENIED, "{what}");
}

fn grant(until: &str) -> String {
    let holder = json!({ "to": "account", "id": "7" });
    json!({ "media": "m", "holder": holder, "until": until, "downloads": 1 }).to_string()
}

const GATE: &str = r#"[{"name":"a","password_setting":"code",
    "answer":{"show":"teaser","message":"Soon"}}]"#;
const REDIRECTS: &str = r#"[{"pattern":"/old","target":"/new"}]"#;
const LINK: &str = r#"{"path":"/go","target":"https://shop.example/","status":302}"#;

/// Every import, each called as it should be: its name and what came of it.
macro_rules! every {
    ($guest:expr) => {{
        let guest = $guest;
        vec![
            (
                "upload_info",
                import!(guest, upload_info("upload-1")).map(|_| ()),
            ),
            (
                "upload_read",
                import!(guest, upload_read("upload-1", 0_u64, 1_u32)).map(|_| ()),
            ),
            ("upload_keep", import!(guest, upload_keep("upload-1"))),
            (
                "upload_delete",
                import!(guest, upload_delete("upload-1")).map(|_| ()),
            ),
            (
                "upload_promote",
                import!(guest, upload_promote("upload-1", r#"{"name":"a"}"#)).map(|_| ()),
            ),
            (
                "client_signals",
                import!(guest, client_signals()).map(|_| ()),
            ),
            (
                "client_listed",
                import!(guest, client_listed("blocked")).map(|_| ()),
            ),
            (
                "client_address",
                import!(guest, client_address()).map(|_| ()),
            ),
            (
                "visitor_contact",
                import!(guest, visitor_contact()).map(|_| ()),
            ),
            ("guest_id", import!(guest, guest_id(false)).map(|_| ())),
            ("guest_id", import!(guest, guest_id(true)).map(|_| ())),
            ("remember", import!(guest, remember("poll", 30_u32))),
            ("remembered", import!(guest, remembered("poll")).map(|_| ())),
            (
                "file_grant",
                import!(guest, file_grant(grant(&super::content::later(30)))).map(|_| ()),
            ),
            ("file_revoke", import!(guest, file_revoke("g")).map(|_| ())),
            (
                "consent_set",
                import!(guest, consent_set(r#"{"outside":true}"#)),
            ),
            ("gate_set", import!(guest, gate_set(GATE))),
            (
                "redirect_rules_set",
                import!(guest, redirect_rules_set(REDIRECTS)),
            ),
            ("short_link_set", import!(guest, short_link_set(LINK))),
            (
                "short_link_remove",
                import!(guest, short_link_remove("/go")).map(|_| ()),
            ),
            (
                "site_file_set",
                import!(guest, site_file_set("llms.txt", "x")),
            ),
            (
                "sitemap_set",
                import!(guest, sitemap_set(r#"[{"path":"list"}]"#)),
            ),
            (
                "cards_visible",
                import!(guest, cards_visible("{}")).map(|_| ()),
            ),
        ]
    }};
}

#[tokio::test]
async fn nothing_works_without_its_capability() {
    let mut guest = forms(administrator(true));
    guest.granted.clear();
    for (what, outcome) in every!(&guest) {
        denied(what, outcome);
    }
    // One that needs two is not had with either.
    for (one, two) in [("uploads", "files:grant"), ("media:write", "media:read")] {
        guest.granted = [one, two]
            .map(|held| held.parse().expect("capability"))
            .to_vec();
        denied(
            "promote",
            import!(guest, upload_promote("upload-1", r#"{"name":"a"}"#)),
        );
        denied(
            "grant",
            import!(guest, file_grant(grant(&super::content::later(30)))),
        );
    }
    assert!(
        guest.host.calls().is_empty(),
        "nothing refused reached the host"
    );
}

#[tokio::test]
async fn a_visitor_is_known_only_on_their_own_request() {
    const OF_A_VISITOR: &[&str] = &[
        "client_signals",
        "client_listed",
        "client_address",
        "visitor_contact",
        "guest_id",
        "remember",
        "remembered",
        "consent_set",
        "cards_visible",
    ];
    let hook = forms(None);
    let mut job = forms(None);
    job.origin.job = true;
    for guest in [&hook, &job] {
        for (what, outcome) in every!(guest) {
            if OF_A_VISITOR.contains(&what) {
                denied(what, outcome);
            }
        }
        denied("consent", import!(guest, consent_get()));
    }
}

#[tokio::test]
async fn looking_at_a_page_sets_no_cookie() {
    let guest = forms(visitor(false));
    denied("guest", import!(guest, guest_id(true)));
    denied("remember", import!(guest, remember("poll", 30_u32)));
    denied(
        "consent",
        import!(guest, consent_set(r#"{"outside":true}"#)),
    );
    assert_eq!(import!(guest, guest_id(false)), Ok(None));
    assert_eq!(import!(guest, remembered("poll")), Ok(false));

    let guest = forms(visitor(true));
    assert_eq!(
        import!(guest, guest_id(true)),
        Ok(Some("guest-1".to_owned()))
    );
    import!(guest, remember("poll", 30_u32)).expect("remembered");
    import!(guest, consent_set(r#"{"outside":true}"#)).expect("kept");
    let calls = guest.host.calls();
    assert_eq!(
        calls[0].detail, "cart",
        "the declared guest scope, not one it names"
    );
}

#[tokio::test]
async fn no_visitor_changes_the_site_for_everyone() {
    macro_rules! changes {
        ($guest:expr) => {
            every!($guest).into_iter().filter(|(what, _)| {
                [
                    "gate_set",
                    "redirect_rules_set",
                    "site_file_set",
                    "sitemap_set",
                ]
                .contains(what)
            })
        };
    }
    macro_rules! links {
        ($guest:expr) => {
            every!($guest)
                .into_iter()
                .filter(|(what, _)| what.starts_with("short_link"))
        };
    }
    let hook = forms(None);
    let mut job = forms(None);
    job.origin.job = true;
    // An administrator who follows a link changes nothing either.
    for guest in [&forms(visitor(true)), &forms(administrator(false)), &hook] {
        for (what, outcome) in changes!(guest).chain(links!(guest)) {
            denied(what, outcome);
        }
    }
    let administrator = forms(administrator(true));
    for (what, outcome) in changes!(&administrator).chain(links!(&administrator)) {
        outcome.expect(what);
    }
    for (what, outcome) in changes!(&job) {
        outcome.expect(what);
    }
    for (what, outcome) in links!(&job) {
        denied(what, outcome);
    }
}

#[tokio::test]
async fn uploads_are_this_packages_and_read_in_parts() {
    let guest = forms(visitor(true));
    let id = guest.host.with_services("forms", |memory| {
        memory
            .visitors
            .upload("cv.pdf", "application/pdf", b"%PDF-1.7")
    });
    guest.host.with_services("other", |memory| {
        memory.visitors.upload("a.pdf", "application/pdf", b"%PDF");
        memory.visitors.upload("b.pdf", "application/pdf", b"%PDF");
    });
    let read = import!(guest, upload_read(id.as_str(), 5_u64, 1024_u32));
    assert_eq!(read, Ok(b"1.7".to_vec()));
    let beyond = import!(guest, upload_read(id.as_str(), u64::MAX, 1_u32));
    assert_eq!(beyond, Ok(Vec::new()));
    for length in [0, 1024 * 1024 + 1, u32::MAX] {
        let read = import!(guest, upload_read(id.as_str(), 0_u64, length));
        assert_eq!(read, Err(codes::INVALID.into()), "{length}");
    }
    // The other package's second file is nobody's here.
    for outcome in [
        import!(guest, upload_info("upload-2")).map(|_| ()),
        import!(guest, upload_read("upload-2", 0_u64, 1_u32)).map(|_| ()),
        import!(guest, upload_keep("upload-2")),
        import!(guest, upload_promote("upload-2", r#"{"name":"a.pdf"}"#)).map(|_| ()),
    ] {
        assert_eq!(outcome, Err(codes::NOT_FOUND.into()));
    }
    let path = import!(guest, upload_promote(id.as_str(), r#"{"name":"../a.pdf"}"#));
    assert_eq!(path, Err(codes::INVALID.into()));
}

#[tokio::test]
async fn the_address_is_not_given_away() {
    let guest = forms(visitor(true));
    // Only what an administrator typed is compared: not a range, nor another kind of setting.
    for setting in ["10.0.0.0/8", "greeting", "code", "", "other"] {
        let listed = import!(guest, client_listed(setting));
        assert_eq!(listed, Err(codes::INVALID.into()), "{setting}");
    }
    assert!(guest.host.calls().is_empty());
    assert_eq!(import!(guest, client_listed("blocked")), Ok(false));
}

#[tokio::test]
async fn contact_is_the_persons_own() {
    let person = |account: &str| Contact {
        account: account.into(),
        name: "Ann".into(),
        address: Some("ann@example.org".into()),
    };
    let guest = forms(visitor(false));
    guest.host.with_services("forms", |memory| {
        memory.visitors.contact = Some(person("8"))
    });
    assert_eq!(import!(guest, visitor_contact()), Ok(None));
    guest.host.with_services("forms", |memory| {
        memory.visitors.contact = Some(person("7"))
    });
    assert!(import!(guest, visitor_contact()).expect("theirs").is_some());
    let anonymous = forms(Some(RequestScope::default()));
    assert_eq!(import!(anonymous, visitor_contact()), Ok(None));
    assert!(anonymous.host.calls().is_empty());
}

#[tokio::test]
async fn hostile_values_are_refused() {
    let guest = forms(administrator(true));
    let invalid = |what: &str, outcome: Result<(), String>| {
        assert_eq!(outcome, Err(codes::INVALID.into()), "{what}");
    };
    for until in ["2001-01-01T00:00:00Z", "9999-01-01T00:00:00Z", "never"] {
        invalid(until, import!(guest, file_grant(grant(until))).map(|_| ()));
    }
    for setting in ["greeting", "other"] {
        let rules = GATE.replace("code", setting);
        invalid("a password in the open", import!(guest, gate_set(rules)));
    }
    let admin =
        r#"[{"name":"a","scope":{"path":"/admin"},"answer":{"show":"teaser","message":""}}]"#;
    invalid(
        "closing the administration",
        import!(guest, gate_set(admin)),
    );
    let out = r#"[{"pattern":"/old","target":"https://evil.example/"}]"#;
    invalid(
        "a redirect elsewhere",
        import!(guest, redirect_rules_set(out)),
    );
    let link = LINK.replace("https://shop.example/", "javascript:alert(1)");
    invalid("a script", import!(guest, short_link_set(link)));
    for (name, text) in [
        ("index.html", "x"),
        ("index.html", ""),
        ("robots.txt", "Disallow: /"),
    ] {
        invalid(name, import!(guest, site_file_set(name, text)));
    }
    for choices in ["null", r#"{"everything":true}"#, r#"{"outside":"yes"}"#] {
        invalid("consent", import!(guest, consent_set(choices)));
    }
    invalid("a key", import!(guest, remember("Poll 1", 30_u32)));
    invalid("for ever", import!(guest, remember("poll", 366_u32)));
    invalid(
        "a limit",
        import!(guest, cards_visible(r#"{"limit":1000}"#)).map(|_| ()),
    );
    assert!(
        guest.host.calls().is_empty(),
        "nothing refused reached the host"
    );
    import!(guest, site_file_set("indexnow", "")).expect("taken away");
}

/// The reader of a name is the visitor, whom the host knows, or in a job the one a mail goes to.
#[tokio::test]
async fn attack_a_name_is_told_only_to_who_may_see_accounts() {
    let asking = |scope: Option<RequestScope>| {
        let mut guest = forms(scope);
        guest.granted.push(Capability::AccountsAsk);
        guest.host.with_services("forms", |memory| {
            memory.visitors.names.insert("9".into(), "Ann".into());
            memory.visitors.may_see_accounts.insert("8".into());
        });
        guest
    };
    let name = |reader: Option<&str>| (String::from("9"), reader.map(str::to_owned));
    let mut job = asking(None);
    job.origin.job = true;
    let (account, reader) = name(Some("8"));
    assert_eq!(
        import!(job, account_name(account, reader)),
        Ok(Some("Ann".to_owned()))
    );
    let (account, reader) = name(Some("7"));
    assert_eq!(import!(job, account_name(account, reader)), Ok(None));
    let (account, reader) = name(None);
    denied(
        "a job for nobody",
        import!(job, account_name(account, reader)),
    );

    // Visitor 7 may not, and cannot name somebody who may.
    let request = asking(visitor(true));
    let (account, reader) = name(None);
    assert_eq!(import!(request, account_name(account, reader)), Ok(None));
    let (account, reader) = name(Some("8"));
    denied(
        "another reader",
        import!(request, account_name(account, reader)),
    );
    let anonymous = asking(Some(RequestScope::default()));
    let (account, reader) = name(None);
    assert_eq!(import!(anonymous, account_name(account, reader)), Ok(None));
    let hook = asking(None);
    let (account, reader) = name(Some("8"));
    denied("a hook", import!(hook, account_name(account, reader)));
}
