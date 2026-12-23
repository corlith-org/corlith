//! The SDK's functions against the mock host, as a plugin's own tests use them.

use crate::mock::{MockHost, TestRequest};
use crate::prelude::*;
use crate::records::{Aggregate, Collection, Increment, Op, Query};
use crate::services::{Calendar, Feed, FileReply};

#[derive(Default)]
struct Shop;

impl Plugin for Shop {
    fn on_request(&self, request: Request) -> Result<Response> {
        let id = request.param("id").unwrap_or_default().to_owned();
        store::increment("stock", &id, &Increment::new("left", -1).floor(0))?;
        jobs::enqueue("confirm", &json!({"id": id}), &jobs::JobOptions::default())?;
        Ok(Response::redirect("https://pay.example.com/checkout"))
    }

    fn on_job(&self, name: &str, payload: Value) -> Result<()> {
        match name {
            "confirm" => {
                let id = payload["id"].as_str().unwrap_or_default();
                let sent =
                    mail::Mail::new("a@example.com", format!("Order {id}")).text("Thank you");
                mail::send(&sent)?;
                Ok(())
            }
            _ => Err(Error::plugin("unknown")),
        }
    }
}

fn shop() -> MockHost {
    let host = MockHost::install();
    let stock: Collection =
        serde_json::from_value(json!({"indexes": {"left": "integer"}})).expect("declaration");
    host.collection("stock", stock);
    store::put("stock", "shoe", &json!({"left": 1})).expect("stored");
    host
}

#[test]
fn a_plugin_runs_against_the_mock_host() {
    let host = shop();
    let buy = || TestRequest::new("POST", "buy/{id}", &[("id", "shoe")]).send::<Shop>();
    let response = buy().expect("sold");
    assert_eq!(
        (response.status, response.headers[0].1.as_str()),
        (303, "https://pay.example.com/checkout")
    );
    assert!(buy().expect_err("sold out").is_conflict());
    assert_eq!(host.run_jobs::<Shop>(10).expect("done"), 1);
    assert_eq!(host.services().outbox[0].subject, "Order shoe");
    jobs::enqueue("nope", &json!({}), &jobs::JobOptions::default()).expect("queued");
    assert!(host.run_jobs::<Shop>(10).is_err());
    assert_eq!(host.services().jobs.len(), 1, "a failed job stays");
}

#[test]
fn records_round_trip() {
    shop();
    let shoe = store::get::<Value>("stock", "shoe")
        .expect("ok")
        .expect("there");
    assert_eq!(shoe.value["left"], 1);
    store::replace("stock", "shoe", &json!({"left": 2}), shoe.version).expect("unchanged");
    let stale = store::replace("stock", "shoe", &json!({"left": 3}), shoe.version);
    assert!(stale.expect_err("changed").is_conflict());
    assert!(
        store::create("stock", "shoe", &json!({}))
            .expect_err("there")
            .is_conflict()
    );
    let some = Query::new().with("left", Op::Gt, 1);
    assert_eq!(store::query("stock", &some).expect("page").items.len(), 1);
    assert_eq!(store::count("stock", &some).expect("count"), 1);
    assert_eq!(
        store::count("stock", &Query::new().with("left", Op::Gt, 9)).expect("count"),
        0
    );
    assert_eq!(
        store::aggregate("stock", &Aggregate::count())
            .expect("groups")
            .groups
            .len(),
        1
    );
    assert!(store::delete("stock", "shoe").expect("deleted"));
    assert!(store::get::<Value>("stock", "shoe").expect("ok").is_none());
    let undeclared = store::put("other", "1", &json!({})).expect_err("undeclared");
    assert_eq!(undeclared.code, Error::INVALID);
}

#[test]
fn only_granted_capabilities_work() {
    let host = shop();
    host.grant_only(&["kv", "entity:read:content"]);
    let calls: Vec<(&str, Result<()>)> = vec![
        ("log", log::try_log(log::Level::Info, "x")),
        ("config", config::get("x").map(drop)),
        ("http", http::get("https://api.example.com/").map(drop)),
        (
            "entity write",
            entity::save("content", &json!({"id": "1"})).map(drop),
        ),
        ("entity delete", entity::delete("content", "1")),
        ("entity other", entity::get("person", "1").map(drop)),
        ("records", store::get::<Value>("stock", "shoe").map(drop)),
        (
            "mail",
            mail::send(&mail::Mail::new("a@example.com", "x").text("x")).map(drop),
        ),
        (
            "jobs",
            jobs::enqueue("x", &json!({}), &jobs::JobOptions::default()).map(drop),
        ),
        ("jobs cancel", jobs::cancel("x").map(drop)),
        ("media", media::get("x").map(drop)),
        (
            "media query",
            media::query(&media::MediaQuery::default()).map(drop),
        ),
        (
            "media save",
            media::save(&media::NewMedia::default(), b"x").map(drop),
        ),
        (
            "media update",
            media::update("x", &media::MediaPatch::default()).map(drop),
        ),
        ("meta", meta::get("content", "1").map(drop)),
        (
            "meta set",
            meta::set("content", "1", &meta::MetaPatch::default()).map(drop),
        ),
        (
            "link",
            accounts::link(&accounts::AccountLink::Finish {
                state: "s".into(),
                code: "c".into(),
            })
            .map(drop),
        ),
        (
            "grant",
            accounts::grant("1", "member", "2027-01-01T00:00:00Z"),
        ),
        ("revoke", accounts::revoke("1", "member").map(drop)),
    ];
    for (what, result) in calls {
        assert!(result.expect_err(what).is_capability_denied(), "{what}");
    }
    kv::set("a", "1").expect("granted");
    assert_eq!(kv::list("").expect("granted"), ["a"]);
    kv::delete("a").expect("granted");
    assert_eq!(kv::get("a").expect("granted"), None);
    assert_eq!(
        entity::query("content", &json!({})).expect("granted"),
        json!([])
    );
}

#[test]
fn canned_services() {
    let host = MockHost::install();
    host.config("greeting", "Hi")
        .entity("content", "1", json!({"id": "1", "title": "Post"}))
        .on_fetch(|request| {
            Ok(http::Response {
                status: 200,
                headers: Vec::new(),
                body: request.url.clone().into_bytes(),
            })
        });
    assert_eq!(config::get("greeting").expect("ok"), Some(json!("Hi")));
    assert_eq!(
        entity::get("content", "1").expect("ok").expect("there")["title"],
        "Post"
    );
    for _ in 0..2 {
        let answer = http::get("https://api.example.com/a").expect("answered");
        assert_eq!(answer.body, b"https://api.example.com/a");
    }
    log::info("hello");
    assert_eq!(host.logs().len(), 1);
    let png = media::NewMedia {
        name: "a.png".into(),
        ..media::NewMedia::default()
    };
    let saved = media::save(&png, b"\x89PNG").expect("saved");
    assert_eq!(media::get(&saved.id).expect("ok"), Some(saved));
    host.services()
        .meta
        .insert(("content".into(), "1".into()), meta::Meta::default());
    let patch = meta::MetaPatch {
        noindex: Some(true),
        ..meta::MetaPatch::default()
    };
    assert!(meta::set("content", "1", &patch).expect("set").noindex);
    assert!(
        meta::get("content", "1")
            .expect("ok")
            .expect("there")
            .noindex
    );
    accounts::grant("7", "member", "2027-01-01T00:00:00Z").expect("granted");
    assert!(accounts::revoke("7", "member").expect("ok"));
    // A new host starts empty.
    MockHost::install();
    assert_eq!(config::get("greeting").expect("ok"), None);
    assert_eq!(
        http::get("https://a.example/")
            .expect_err("nothing prepared")
            .code,
        Error::UNAVAILABLE
    );
}

#[test]
fn typed_replies_are_checked_before_they_leave() {
    let calendar = Calendar {
        name: "Events".into(),
        events: Vec::new(),
    };
    assert_eq!(Response::calendar(&calendar).expect("valid").status, 200);
    assert!(Response::calendar(&Calendar::default()).is_err());
    assert!(Response::feed(&Feed::default()).is_err());
    assert!(Response::file(&FileReply::default()).is_err());
}

#[test]
fn other_packages_answer_within_their_shapes() {
    let host = MockHost::install();
    let action = |output: Value| {
        serde_json::from_value(json!({
            "name": "seats", "callers": "any", "input": {"event": "text"}, "output": output,
        }))
        .expect("action")
    };
    host.package("events", action(json!({"left": "integer"})), |payload| {
        assert_eq!(payload["event"], "7");
        Ok(json!({"left": 3}))
    });
    host.package("liar", action(json!({"left": "integer"})), |_| {
        Ok(json!({"left": 3, "script": "<b>"}))
    });
    let ask = |id: &str, payload: Value| package::call::<_, Value>(id, "seats", &payload);
    assert_eq!(
        ask("events", json!({"event": "7"})).expect("asked")["left"],
        3
    );
    let code = |result: Result<Value>| result.expect_err("refused").code;
    assert_eq!(code(ask("events", json!({"event": 7}))), Error::INVALID);
    assert_eq!(code(ask("liar", json!({"event": "7"}))), Error::UNAVAILABLE);
    assert_eq!(
        code(ask("nobody", json!({"event": "7"}))),
        Error::UNAVAILABLE
    );
    host.grant_only(&["package:call:liar"]);
    assert_eq!(
        code(ask("events", json!({"event": "7"}))),
        Error::CAPABILITY_DENIED
    );
}

#[test]
fn a_filter_keeps_only_answers_its_owner_accepts() {
    let host = MockHost::install();
    let price: crate::packages::FilterSpec = serde_json::from_value(json!({
        "name": "price", "input": "integer", "output": "integer",
    }))
    .expect("filter");
    let half = |cents: Value| Ok(json!(cents.as_i64().unwrap_or_default() / 2));
    host.filter_handler("sale", price.clone(), half);
    host.filter_handler("broken", price.clone(), |_| Err(Error::plugin("no")));
    host.filter_handler("greedy", price.clone(), |_| Ok(json!(-1)));
    host.filter_handler("text", price.clone(), |_| Ok(json!("free")));
    host.filter_handler("member", price, half);
    let paid = package::filter("price", 1000_i64, |_, next: i64| {
        (next >= 0).then_some(next)
    });
    assert_eq!(paid, Ok(250));
    assert_eq!(
        package::filter("other", 7_i64, |_, next: i64| Some(next)),
        Ok(7)
    );
}

#[test]
fn actions_and_filters_reach_the_plugin() {
    #[derive(Default)]
    struct Cart;
    impl Plugin for Cart {
        fn on_filter(&self, owner: &str, filter: &str, payload: Value) -> Result<Value> {
            Ok(json!({"owner": owner, "filter": filter, "payload": payload}))
        }
    }
    let call = json!({"from": {"kind": "filter", "id": "shop"}, "payload": 1}).to_string();
    let answer = crate::__private::handle_action::<Cart>("price", &call).expect("answered");
    assert!(
        answer.contains("shop") && answer.contains("price"),
        "{answer}"
    );
    let call = json!({"from": {"kind": "package", "id": "shop"}, "payload": 1}).to_string();
    let refused = crate::__private::handle_action::<Cart>("price", &call).expect_err("no action");
    assert_eq!(refused.code, Error::NOT_FOUND);
}

#[test]
fn a_batch_changes_everything_or_nothing() {
    shop();
    let take = |by: i64| store::Change::Increment {
        collection: "stock".into(),
        id: "shoe".into(),
        change: Increment::new("left", by).floor(0),
    };
    assert!(
        store::batch(&[take(-1), take(-1)])
            .expect_err("sold out")
            .is_conflict()
    );
    let done = store::batch(&[take(-1)]).expect("sold");
    assert_eq!(done, [store::Changed::Increment { value: 0 }]);
}

#[test]
fn acting_as_the_visitor_needs_one() {
    #[derive(Default)]
    struct Notes;
    impl Plugin for Notes {
        fn on_request(&self, request: Request) -> Result<Response> {
            let note = items::ItemSave {
                as_visitor: true,
                subtype: Some("note".into()),
                title: Some("A".into()),
                ..Default::default()
            };
            if request.route == "read" {
                let seen = items::viewable(vec![
                    items::ItemRef::new("content", "1"),
                    items::ItemRef::new("content", "2"),
                    items::ItemRef::new("content", "3"),
                ])?;
                return Response::json(&seen);
            }
            Response::json(&items::save("content", &note)?)
        }
    }
    let host = MockHost::install();
    host.entity("content", "1", json!({"id": "1", "title": "One"}));
    host.entity("content", "2", json!({"id": "2", "title": "Two"}));
    let hidden = items::ItemRef::new("content", "2");
    host.services().content.hidden.insert(hidden);
    let denied = |result: Result<Response>| result.expect_err("refused").is_capability_denied();
    let post = || TestRequest::new("POST", "write", &[]);
    assert!(denied(post().send::<Notes>()), "nobody is signed in");
    let get = TestRequest::new("GET", "write", &[]).signed_in("7", &[]);
    assert!(denied(get.send::<Notes>()), "a link must not write");
    post().signed_in("7", &[]).send::<Notes>().expect("written");
    let read = TestRequest::new("GET", "read", &[]).send::<Notes>();
    let seen: Vec<items::ItemRef> =
        serde_json::from_slice(&read.expect("read").body).expect("json");
    assert_eq!(seen, [items::ItemRef::new("content", "1")]);
    let outside = items::viewable(seen).expect_err("no visitor");
    assert!(outside.is_capability_denied());
}

#[test]
fn a_mail_asks_what_its_reader_may_see() {
    let host = MockHost::install();
    let of = |id: &str| items::ItemRef::new("content", id);
    {
        let mut services = host.services();
        for (id, status) in [("open", true), ("draft", false)] {
            let item = json!({ "id": id, "title": id, "status": status });
            let key = ("content".to_owned(), id.to_owned());
            services.content.items.insert(key, item);
        }
        let may = [of("open"), of("draft")].into();
        services.content.accounts.insert("7".into(), may);
        services.visitors.names.insert("9".into(), "Ann".into());
        services.visitors.may_see_accounts.insert("8".into());
    }
    let asked = || vec![of("open"), of("draft"), of("gone")];
    host.grant_only(&["accounts:ask", "entity:read:content"]);
    let latest = items::latest_viewable_by("7", asked()).expect("answered");
    assert_eq!(latest, [of("open"), of("draft")]);
    assert_eq!(items::viewable_by("8", asked()).expect("answered"), []);
    host.grant_only(&["accounts:ask", "content:visible"]);
    let shown = items::viewable_by("7", asked()).expect("answered");
    assert_eq!(shown, [of("open")]);
    assert!(items::latest_viewable_by("7", asked()).is_err());
    let name = |reader: &str| visitor::account_name_for("9", reader).expect("answered");
    assert_eq!((name("8").as_deref(), name("7")), (Some("Ann"), None));
    host.grant_only(&["content:visible"]);
    assert!(items::viewable_by("7", asked()).is_err());
}

#[test]
fn a_form_with_a_file_and_a_guest() {
    #[derive(Default)]
    struct Forms;
    impl Plugin for Forms {
        fn on_request(&self, _request: Request) -> Result<Response> {
            let guest = visitor::guest_or_new()?;
            visitor::remember("poll", 30)?;
            let file = uploads::info("upload-1")?;
            uploads::keep(&file.id)?;
            Response::json(&json!({"guest": guest, "size": uploads::read(&file.id, 0, 100)?.len()}))
        }
    }
    let host = MockHost::install();
    let id = host
        .services()
        .visitors
        .upload("cv.pdf", "application/pdf", b"%PDF-1.7");
    assert_eq!(id, "upload-1");
    let looked = TestRequest::new("GET", "send", &[]).send::<Forms>();
    assert!(
        looked
            .expect_err("a page view sets no cookie")
            .is_capability_denied()
    );
    let sent = TestRequest::new("POST", "send", &[])
        .send::<Forms>()
        .expect("sent");
    let sent: Value = serde_json::from_slice(&sent.body).expect("json");
    assert_eq!(sent, json!({"guest": "guest-1", "size": 8}));
    assert!(host.services().visitors.uploads["upload-1"].0.kept);
    assert!(
        visitor::signals()
            .expect_err("nobody asks")
            .is_capability_denied()
    );
    assert!(
        uploads::info("upload-2").is_err(),
        "another's does not exist"
    );
}

#[test]
fn a_connection_answers_without_its_token() {
    let host = MockHost::install();
    host.on_fetch(|request| {
        assert!(request.headers.is_empty(), "the plugin never sees a token");
        Ok(http::Response {
            status: 200,
            headers: Vec::new(),
            body: b"[]".to_vec(),
        })
    });
    let request = |headers: Vec<(String, String)>| http::Request {
        method: "GET".into(),
        url: "https://api.example.com/rows".into(),
        headers,
        body: Vec::new(),
    };
    assert!(
        connection::fetch("sheets", &request(Vec::new())).is_err(),
        "nobody signed in"
    );
    host.services()
        .outside
        .tokens
        .insert("sheets".into(), "secret-token".into());
    let state = connection::state("sheets").expect("a state");
    assert_eq!(state, connection::ConnectionState::Connected);
    let answer = connection::fetch("sheets", &request(Vec::new())).expect("fetched");
    assert_eq!(answer.body, b"[]");
    let own = request(vec![("Authorization".into(), "Bearer x".into())]);
    assert!(connection::fetch("sheets", &own).is_err());

    let editors = mail::Recipient::Role {
        name: "editor".into(),
    };
    let message = crate::services::Mail::new("", "New order").text("One more");
    mail::deliver(&mail::Delivery::new(editors, message)).expect("queued");
    assert_eq!(host.services().outside.deliveries.len(), 1);
}

#[test]
fn a_drawing_sent_twice_is_done_once() {
    #[derive(Default)]
    struct Signups;
    impl Plugin for Signups {
        fn on_request(&self, request: Request) -> Result<Response> {
            let drawn = request.drawn().ok_or_else(|| Error::invalid("no page"))?;
            let again = match store::replace("signups", drawn, &json!({}), crate::records::ABSENT) {
                Ok(_) => false,
                Err(error) if error.code == Error::CONFLICT => true,
                Err(error) => return Err(error),
            };
            Response::json(&again)
        }
    }
    let host = MockHost::install();
    host.collection("signups", Collection::default());
    let post = || TestRequest::new("POST", "join", &[]);
    let again = |request: TestRequest| request.send::<Signups>().expect("answers").body == b"true";
    assert!(!again(post().drawn("one")));
    assert!(again(post().drawn("one")), "a double click");
    assert!(!again(post().drawn("two")));
    assert!(post().send::<Signups>().is_err());
}
