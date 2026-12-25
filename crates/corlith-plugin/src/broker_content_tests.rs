//! Content through interface 0.3, as a package that wants more than it was given asks for it.

use serde_json::{Value, json};

use super::*;
use crate::bindings::corlith::plugin::content::Host as _;
use crate::content::{ItemRef, PageSnapshot};
use crate::scope::RequestScope;

const NOTES: &str = r#"
    id = "notes"
    name = "Notes"
    version = "1.0.0"
    api_version = "0.3"
    capabilities = [
        "entity:read:content", "entity:write:content", "content:dates", "translations:publish",
        "content:preview", "page:inspect", "media:write",
    ]
"#;

fn notes(account: Option<&str>, changes: bool) -> Guest {
    let mut guest = Guest::of(NOTES);
    guest.origin.scope = Some(Arc::new(RequestScope {
        account: account.map(str::to_owned),
        changes,
        ..RequestScope::default()
    }));
    guest.host.with_services("notes", |memory| {
        for id in ["1", "2"] {
            let key = ("content".to_owned(), id.to_owned());
            memory
                .content
                .items
                .insert(key, json!({"id": id, "title": id}));
        }
        memory.content.hidden.insert(ItemRef::new("content", "2"));
    });
    guest
}

const AS_VISITOR: &str = r#"{"as_visitor":true}"#;

fn denied<T: std::fmt::Debug>(what: &str, outcome: Result<T, String>) {
    let code = outcome.expect_err(what);
    assert_eq!(code, codes::CAPABILITY_DENIED, "{what}");
}

pub(super) fn later(days: i64) -> String {
    let day = 24 * 60 * 60;
    let days = (super::super::content::now() + days * day) / day;
    // Any day of that length from now will do: count from a known one.
    let mut time = "2026-01-01T00:00:00Z".to_owned();
    for year in 2026..2100 {
        for month in 1..=12 {
            for date in 1..=31 {
                let text = format!("{year:04}-{month:02}-{date:02}T00:00:00Z");
                match crate::records::unix_seconds(&text) {
                    Some(at) if at / day <= days => time = text,
                    Some(_) => return time,
                    None => {}
                }
            }
        }
    }
    time
}

#[tokio::test]
async fn a_person_is_acted_for_only_on_their_own_request() {
    let save = json!({"id": "1", "title": "New", "as_visitor": true}).to_string();
    let translation = json!({"language": "fr", "title": "Un", "as_visitor": true}).to_string();
    let order = json!({"list": "a", "positions": {"1": 1}, "as_visitor": true}).to_string();
    macro_rules! writes {
        ($guest:expr) => {
            [
                import!($guest, content_save("content", save.as_str())).map(|_| ()),
                import!(
                    $guest,
                    translation_save("content", "1", translation.as_str())
                )
                .map(|_| ()),
                import!($guest, order_set("content", order.as_str())),
                import!(
                    $guest,
                    visitor_media_save(r#"{"name":"a.png"}"#, b"\x89PNG")
                )
                .map(|_| ()),
                import!($guest, content_delete("content", "1", AS_VISITOR)),
            ]
        };
    }
    let query = AS_VISITOR;

    let anonymous = notes(None, true);
    let opened_a_link = notes(Some("7"), false);
    let mut job = notes(None, true);
    job.origin.scope = None;
    job.origin.job = true;
    for (what, guest) in [
        ("anonymous", &anonymous),
        ("a GET", &opened_a_link),
        ("a job", &job),
    ] {
        for outcome in writes!(guest) {
            denied(what, outcome);
        }
    }
    for (what, guest) in [("anonymous", &anonymous), ("a job", &job)] {
        denied(
            what,
            import!(guest, content_get("content", "1", AS_VISITOR)),
        );
        denied(what, import!(guest, content_query("content", query)));
    }
    for guest in [&anonymous, &opened_a_link, &job] {
        assert!(
            guest.host.calls().is_empty(),
            "nothing refused reached the host"
        );
    }
    for (what, guest) in [("anonymous", &anonymous), ("a job", &job)] {
        denied(
            what,
            import!(guest, content_at("content", "/a", AS_VISITOR)),
        );
    }
    // Reading as the person is no change.
    let seen = import!(opened_a_link, content_get("content", "2", AS_VISITOR));
    assert_eq!(seen, Ok(None), "hidden from them");
    let own = import!(opened_a_link, content_get("content", "2", "{}")).expect("read");
    assert!(own.is_some(), "the package's own grant");

    let person = notes(Some("7"), true);
    for outcome in writes!(person) {
        outcome.expect("done");
    }
    let calls = person.host.calls();
    assert_eq!(calls.len(), 5);
    assert!(calls.iter().all(|call| call.detail == "7"), "{calls:?}");
}

#[tokio::test]
async fn acting_for_a_person_never_widens_the_packages_grant() {
    let mut guest = notes(Some("7"), true);
    let all = guest.granted.clone();
    let without = |capability: &str| {
        let missing: Capability = capability.parse().expect("valid");
        all.iter()
            .filter(|held| **held != missing)
            .cloned()
            .collect()
    };
    let save = |change: Value| {
        let mut save = json!({"id": "1", "as_visitor": true});
        for (key, value) in change.as_object().expect("fields") {
            save[key] = value.clone();
        }
        save.to_string()
    };
    guest.granted = without("entity:write:content");
    denied(
        "save",
        import!(guest, content_save("content", save(json!({"title": "x"})))),
    );
    denied(
        "delete",
        import!(guest, content_delete("content", "1", AS_VISITOR)),
    );
    guest.granted = without("entity:read:content");
    denied(
        "get",
        import!(guest, content_get("content", "1", AS_VISITOR)),
    );
    denied("query", import!(guest, content_query("content", "{}")));
    guest.granted = without("media:write");
    let file = import!(guest, visitor_media_save(r#"{"name":"a.png"}"#, b"\x89PNG"));
    denied("media", file);
    guest.granted = without("content:dates");
    for key in ["created", "publish_at", "unpublish_at"] {
        let item = save(json!({ key: "2027-01-01T00:00:00Z" }));
        denied(key, import!(guest, content_save("content", item)));
    }
    guest.granted = without("translations:publish");
    let translation = json!({"language": "fr", "title": "Un", "publish": true}).to_string();
    denied(
        "publish",
        import!(guest, translation_save("content", "1", translation)),
    );
    guest.granted = without("content:preview");
    denied(
        "preview",
        import!(guest, preview_link("content", "1", later(1))),
    );
    denied("withdraw", import!(guest, preview_withdraw("x")));
    guest.granted = all.clone();
    // Another type, and one closed to every package.
    denied("type", import!(guest, content_get("comment", "1", "{}")));
    guest
        .granted
        .push(Capability::EntityRead(Identifier::new("card").expect("id")));
    guest.granted.push(Capability::EntityWrite(
        Identifier::new("card").expect("id"),
    ));
    denied("card", import!(guest, content_get("card", "1", "{}")));
    denied("card", import!(guest, content_query("card", "{}")));
    denied(
        "card",
        import!(guest, content_save("card", save(json!({"title": "x"})))),
    );
    denied("card", import!(guest, preview_link("card", "1", later(1))));
    denied(
        "card",
        import!(guest, can_view(r#"[{"entity_type":"card","id":"1"}]"#)),
    );
    assert!(
        guest.host.calls().is_empty(),
        "nothing refused reached the host"
    );
}

/// `content:visible` alone reads as the visitor, whatever the call says; and nothing else.
#[tokio::test]
async fn what_visitors_see_is_read_as_the_visitor() {
    let only = |capabilities: &[&str], account: Option<&str>| {
        let mut guest = notes(account, true);
        let parsed = capabilities.iter().map(|held| held.parse().expect("valid"));
        guest.granted = parsed.collect();
        guest
    };
    let said = |guest: &Guest| -> Vec<String> {
        let calls = guest.host.calls();
        calls.into_iter().map(|call| call.detail).collect()
    };
    for (account, name) in [(None, "visitor"), (Some("7"), "visitor 7")] {
        let guest = only(&["content:visible"], account);
        for options in ["{}", AS_VISITOR] {
            import!(guest, content_get("content", "1", options)).expect("read");
            import!(guest, content_query("term", options)).expect("read");
        }
        assert_eq!(said(&guest), [name; 4]);
    }
    let mut job = only(&["content:visible"], Some("7"));
    job.origin.scope = None;
    job.origin.job = true;
    import!(job, content_get("content", "1", "{}")).expect("read");
    assert_eq!(said(&job), ["visitor"]);

    // Beside the right to read everything it is what `as_visitor` asks for.
    let both = only(&["content:visible", "entity:read:content"], None);
    import!(both, content_get("content", "1", "{}")).expect("read");
    import!(both, content_get("content", "1", AS_VISITOR)).expect("read");
    assert_eq!(said(&both), ["package", "visitor"]);

    let mut guest = only(&["content:visible"], Some("7"));
    for other in ["media", "user", "card"] {
        denied(other, import!(guest, content_get(other, "1", "{}")));
        denied(other, import!(guest, content_query(other, "{}")));
    }
    let save = r#"{"id":"1","title":"x","as_visitor":true}"#;
    denied("save", import!(guest, content_save("content", save)));
    denied(
        "delete",
        import!(guest, content_delete("content", "1", AS_VISITOR)),
    );
    denied("the old read", import!(guest, entity_get("content", "1")));
    guest.origin.entity_hook = true;
    denied("a hook", import!(guest, content_get("content", "1", "{}")));
    denied("a hook", import!(guest, content_query("content", "{}")));
    assert!(
        guest.host.calls().is_empty(),
        "nothing refused reached the host"
    );
}

#[tokio::test]
async fn what_a_package_writes_is_checked() {
    let guest = notes(Some("7"), true);
    for (what, item) in [
        (
            "another's format",
            json!({"id": "1", "texts": {"body": {"text": "x", "format": "full"}}}),
        ),
        (
            "a hidden format",
            json!({"id": "1", "fields": {"body": {"value": "x", "format": "full"}}}),
        ),
        (
            "a composition of its own",
            json!({"id": "1", "compositions": {"page": {}}}),
        ),
        ("an owner", json!({"id": "1", "owner_id": "1"})),
        ("another's name", json!({"id": "1", "as_user": "1"})),
    ] {
        let saved = import!(guest, content_save("content", item.to_string()));
        assert_eq!(saved, Err(codes::INVALID.into()), "{what}");
    }
    for bad in [
        r#"{"list":"other.list","positions":{"1":1}}"#,
        r#"{"list":"a","positions":{}}"#,
    ] {
        let set = import!(guest, order_set("content", bad));
        assert_eq!(set, Err(codes::INVALID.into()), "{bad}");
    }
    assert!(guest.host.calls().is_empty());
}

#[tokio::test]
async fn preview_links_end() {
    let guest = notes(None, false);
    let link = import!(guest, preview_link("content", "1", later(30))).expect("made");
    for bad in [later(-1), later(92), "never".to_owned(), String::new()] {
        let link = import!(guest, preview_link("content", "1", bad.clone()));
        assert_eq!(link, Err(codes::INVALID.into()), "{bad}");
    }
    let id = serde_json::from_str::<Value>(&link).expect("json")["id"].clone();
    let id = id.as_str().expect("id");
    assert_eq!(import!(guest, preview_withdraw(id)), Ok(true));
    assert_eq!(import!(guest, preview_withdraw(id)), Ok(false));
}

#[tokio::test]
async fn what_a_visitor_may_view_is_asked_for_that_visitor() {
    let mut guest = notes(None, false);
    let items = json!([
        {"entity_type": "content", "id": "1"},
        {"entity_type": "content", "id": "2"},
        {"entity_type": "content", "id": "nothing"},
    ]);
    let may = import!(guest, can_view(items.to_string()));
    assert_eq!(
        may,
        Ok("[true,false,false]".to_owned()),
        "hidden looks like missing"
    );
    assert_eq!(guest.host.calls()[0].detail, "anonymous");
    let many = vec![items[0].clone(); 101];
    for bad in [
        json!([]),
        json!(many),
        json!([{"entity_type": "content", "id": ""}]),
        json!({}),
    ] {
        let may = import!(guest, can_view(bad.to_string()));
        assert_eq!(may, Err(codes::INVALID.into()));
    }
    guest.origin.scope = None;
    denied("no visitor", import!(guest, can_view(items.to_string())));
}

#[tokio::test]
async fn finished_pages_are_read_by_jobs() {
    let mut guest = notes(None, true);
    guest.host.with_services("notes", |memory| {
        let page = ItemRef::new("content", "1");
        memory
            .content
            .snapshots
            .insert(page, PageSnapshot::default());
    });
    denied("a request", import!(guest, page_snapshot("content", "1")));
    guest.origin.scope = None;
    denied("a hook", import!(guest, page_snapshot("content", "1")));
    guest.origin.job = true;
    import!(guest, page_snapshot("content", "1")).expect("read");
    let hidden = import!(guest, page_snapshot("content", "2"));
    assert_eq!(hidden, Err(codes::NOT_FOUND.into()));
}

#[tokio::test]
async fn every_package_may_know_the_site() {
    let mut guest = notes(None, false);
    guest.granted.clear();
    import!(guest, site_info()).expect("no capability needed");
}

/// What `accounts:ask` tells is for jobs, about one account, and never more of an item than the
/// package could read itself.
#[tokio::test]
async fn attack_an_account_is_asked_about_by_jobs_and_only_for_what_the_package_reads() {
    let job = |capabilities: &[&str]| {
        let mut guest = notes(None, true);
        let parsed = capabilities.iter().map(|held| held.parse().expect("valid"));
        guest.granted = parsed.collect();
        guest.origin.scope = None;
        guest.origin.job = true;
        guest.host.with_services("notes", |memory| {
            let of = |id: &str| ItemRef::new("content", id);
            for (id, status) in [("open", true), ("draft", false)] {
                let item = json!({"id": id, "title": id, "status": status});
                let key = ("content".to_owned(), id.to_owned());
                memory.content.items.insert(key, item);
            }
            let all = [of("open"), of("draft"), of("nothing")].into();
            memory.content.accounts.insert("7".into(), all);
        });
        guest
    };
    let items = json!([
        {"entity_type": "content", "id": "open"},
        {"entity_type": "content", "id": "draft"},
        {"entity_type": "content", "id": "nothing"},
    ])
    .to_string();
    let said = |answer: &str| Ok(answer.to_owned());

    let reader = job(&["accounts:ask", "entity:read:content"]);
    let all = import!(reader, account_sees("7", items.clone(), true));
    assert_eq!(all, said("[true,true,false]"));
    // Gone or blocked: not even what everybody sees.
    let gone = import!(reader, account_sees("8", items.clone(), false));
    assert_eq!(gone, said("[false,false,false]"));

    // Published content only: a draft looks like nothing, also through an editor's eyes.
    let mut shown = job(&["accounts:ask", "content:visible"]);
    let some = import!(shown, account_sees("7", items.clone(), false));
    assert_eq!(some, said("[true,false,false]"));
    let calls = shown.host.calls().len();
    denied(
        "latest",
        import!(shown, account_sees("7", items.clone(), true)),
    );
    for other in ["media", "user", "card"] {
        let one = json!([{"entity_type": other, "id": "1"}]).to_string();
        denied(other, import!(shown, account_sees("7", one, false)));
    }
    let many = vec![json!({"entity_type": "content", "id": "open"}); 101];
    for bad in [json!([]), json!(many), json!({})] {
        let may = import!(shown, account_sees("7", bad.to_string(), false));
        assert_eq!(may, Err(codes::INVALID.into()));
    }
    // One account for each call: a list of them is none.
    let list = import!(shown, account_sees("", items.clone(), false));
    assert_eq!(list, Err(codes::INVALID.into()));
    shown.origin.job = false;
    denied(
        "a hook",
        import!(shown, account_sees("7", items.clone(), false)),
    );
    for account in [None, Some("7")] {
        shown.origin.scope = notes(account, true).origin.scope;
        denied(
            "a request",
            import!(shown, account_sees("7", items.clone(), false)),
        );
    }
    assert_eq!(
        shown.host.calls().len(),
        calls,
        "nothing refused reached the host"
    );

    let without = job(&["entity:read:content"]);
    denied(
        "no capability",
        import!(without, account_sees("7", items, false)),
    );
}
