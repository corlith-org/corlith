//! One package asking another, as a hostile caller and a hostile callee would do it.

use serde_json::{Value, json};

use super::*;
use crate::PrincipalClass;
use crate::bindings::corlith::plugin::packages::Host as _;
use crate::host_services::Callee;
use crate::packages::{ActionSpec, CallFrom};
use crate::scope::RequestScope;

const TICKETS: &str = r#"
    id = "tickets"
    name = "Tickets"
    version = "1.0.0"
    api_version = "0.3"
    capabilities = ["package:call:events", "package:call:forms", "records"]
    optional_dependencies = { events = "^1.0", forms = "*", tax = "*" }

    [records.seats]
    indexes = { left = "integer", name = "text" }
    searchable = ["name"]

    [[filters]]
    name = "price"
    input = { cents = "integer" }
    output = { cents = "integer" }
"#;

fn seats(callers: Value) -> ActionSpec {
    serde_json::from_value(json!({
        "name": "seats", "callers": callers,
        "input": {"event": "text"}, "output": {"left": "integer"},
    }))
    .expect("action")
}

fn tickets() -> Guest {
    let guest = Guest::of(TICKETS);
    let offer = |version: &str, callers: Value| Callee {
        version: version.parse().expect("version"),
        actions: vec![seats(callers)],
    };
    guest
        .host
        .set_package("events", offer("1.2.0", json!(["tickets"])));
    guest
        .host
        .set_package("forms", offer("1.0.0", json!(["other"])));
    guest.host.set_answer("events", "seats", json!({"left": 3}));
    guest
}

macro_rules! ask {
    ($guest:expr, $id:expr, $payload:expr) => {
        import!($guest, package_call($id, "seats", $payload))
    };
}

const EVENT: &str = r#"{"event":"7"}"#;

#[tokio::test]
async fn a_package_asks_only_what_it_is_offered() {
    let mut guest = tickets();
    assert_eq!(ask!(guest, "events", EVENT), Ok(r#"{"left":3}"#.to_owned()));
    let nested = guest.host.nested_calls().remove(0);
    let from = CallFrom::Package {
        id: "tickets".into(),
    };
    assert_eq!(nested.call.from, from, "the host says who asks");
    assert_eq!(nested.chain, [guest.manifest.id.clone()]);

    for (what, id, action, payload, code) in [
        (
            "not for this caller",
            "forms",
            "seats",
            EVENT,
            codes::CAPABILITY_DENIED,
        ),
        (
            "no such action",
            "events",
            "sell",
            EVENT,
            codes::CAPABILITY_DENIED,
        ),
        (
            "no capability",
            "tax",
            "seats",
            EVENT,
            codes::CAPABILITY_DENIED,
        ),
        (
            "itself",
            "tickets",
            "seats",
            EVENT,
            codes::CAPABILITY_DENIED,
        ),
        ("not an id", "../events", "seats", EVENT, codes::INVALID),
        ("not JSON", "events", "seats", "{", codes::INVALID),
        (
            "too much",
            "events",
            "seats",
            r#"{"event":"7","from":"admin"}"#,
            codes::INVALID,
        ),
        ("too little", "events", "seats", "{}", codes::INVALID),
    ] {
        let asked = import!(guest, package_call(id, action, payload));
        assert_eq!(asked, Err(code.into()), "{what}");
    }
    assert_eq!(
        guest.host.nested_calls().len(),
        1,
        "nothing refused was asked"
    );

    // A capability without the dependency the manifest must name with it.
    guest
        .granted
        .push("package:call:strangers".parse().expect("valid"));
    let asked = ask!(guest, "strangers", EVENT);
    assert_eq!(asked, Err(codes::CAPABILITY_DENIED.into()));
}

#[tokio::test]
async fn a_callee_is_held_to_what_it_declares() {
    let guest = tickets();
    for answer in [
        json!({"left": "3"}),
        json!({"left": 3, "more": true}),
        json!({}),
        json!(null),
        json!([{"left": 3}]),
    ] {
        guest.host.set_answer("events", "seats", answer.clone());
        let asked = ask!(guest, "events", EVENT);
        assert_eq!(asked, Err(codes::UNAVAILABLE.into()), "{answer}");
    }
    // Out of range, or not running.
    let old = Callee {
        version: "2.0.0".parse().expect("version"),
        actions: vec![seats(json!("any"))],
    };
    guest.host.set_answer("events", "seats", json!({"left": 3}));
    guest.host.set_package("events", old);
    assert_eq!(ask!(guest, "events", EVENT), Err(codes::UNAVAILABLE.into()));
}

#[tokio::test]
async fn calls_end_and_never_go_in_a_circle() {
    let id = |id: &str| Identifier::new(id).expect("id");
    let mut guest = tickets();
    guest.origin.chain = vec![id("shop")];
    ask!(guest, "events", EVENT).expect("the third package");
    guest.origin.chain = vec![id("shop"), id("cart")];
    let deep = ask!(guest, "events", EVENT);
    assert_eq!(deep, Err(codes::CAPABILITY_DENIED.into()), "a fourth");
    guest.origin.chain = vec![id("events")];
    let circle = ask!(guest, "events", EVENT);
    assert_eq!(circle, Err(codes::CAPABILITY_DENIED.into()), "a circle");
    guest.origin.chain.clear();
    guest.origin.deciding = true;
    let decision = ask!(guest, "events", EVENT);
    assert_eq!(
        decision,
        Err(codes::CAPABILITY_DENIED.into()),
        "a cached decision"
    );
}

#[tokio::test]
async fn the_visitor_goes_along_but_not_the_administration() {
    let mut guest = tickets();
    guest.origin.scope = Some(Arc::new(RequestScope {
        account: Some("7".into()),
        admin: true,
        changes: true,
        handle: Some("h".into()),
    }));
    ask!(guest, "events", EVENT).expect("asked");
    let scope = guest.host.nested_calls()[0]
        .scope
        .clone()
        .expect("a visitor");
    assert_eq!(scope.account.as_deref(), Some("7"));
    assert!(!scope.admin);
}

#[tokio::test]
async fn filters_are_the_owners_and_their_handlers_the_hosts() {
    let guest = tickets();
    guest
        .host
        .set_filter_handlers("tickets", "price", &["tax", "sale"]);
    guest.host.set_answer("tax", "price", json!({"cents": 119}));
    guest
        .host
        .set_answer("sale", "price", json!({"cents": "free"}));
    guest
        .host
        .set_answer("events", "price", json!({"cents": 0}));
    let handlers = import!(guest, filter_handlers("price")).expect("listed");
    assert_eq!(handlers, r#"[{"package":"tax"},{"package":"sale"}]"#);
    let price = r#"{"cents":100}"#;
    let call = import!(guest, filter_call("price", "tax", price));
    assert_eq!(call, Ok(r#"{"cents":119}"#.to_owned()));
    for (what, filter, id, payload, code) in [
        (
            "against its shape",
            "price",
            "sale",
            price,
            codes::UNAVAILABLE,
        ),
        ("not a handler", "price", "events", price, codes::NOT_FOUND),
        ("another's filter", "lines", "tax", price, codes::INVALID),
        ("its own shape", "price", "tax", "{}", codes::INVALID),
        ("not an id", "price", "", price, codes::INVALID),
    ] {
        let call = import!(guest, filter_call(filter, id, payload));
        assert_eq!(call, Err(code.into()), "{what}");
    }
    let unknown = import!(guest, filter_handlers("lines"));
    assert_eq!(unknown, Err(codes::INVALID.into()));
}

#[tokio::test]
async fn batches_and_searches_stay_within_the_declaration() {
    let guest = tickets();
    let put = |collection: &str, value: Value| json!({"op": "put", "collection": collection, "id": "1", "value": value});
    let batch = |changes: Value| changes.to_string();
    let take = json!({"op": "increment", "collection": "seats", "id": "1",
        "change": {"field": "left", "by": -1, "floor": 0}});
    let row = put("seats", json!({"left": 1, "name": "Front row"}));
    let done = import!(guest, records_batch(batch(json!([row, take])))).expect("done");
    assert!(done.contains(r#""value":0"#), "{done}");
    let sold_out = import!(guest, records_batch(batch(json!([take]))));
    assert_eq!(sold_out, Err(codes::CONFLICT.into()));

    let reached = guest.host.calls().len();
    let many = vec![take.clone(); 51];
    for bad in [
        json!([]),
        json!(many),
        json!([take, put("orders", json!({}))]),
        json!([take, put("seats", json!({"left": "1"}))]),
        json!([{"op": "drop", "collection": "seats", "id": "1"}]),
        json!({"op": "delete"}),
    ] {
        let done = import!(guest, records_batch(batch(bad.clone())));
        assert_eq!(done, Err(codes::INVALID.into()), "{bad}");
    }
    assert_eq!(guest.host.calls().len(), reached);

    let found = import!(guest, records_query("seats", r#"{"matches":"front"}"#)).expect("found");
    assert!(found.contains("Front row"), "{found}");
    assert_eq!(
        guest.operations().last().map(String::as_str),
        Some("records_search")
    );
}

/// A store that cannot search says so; it never answers with records that do not match.
#[tokio::test]
async fn a_store_without_a_search_is_unavailable() {
    struct Bare;
    impl crate::RecordsService for Bare {}
    let id = Identifier::new("tickets").expect("id");
    let collection = crate::records::Collection::default();
    let query = crate::records::Query::new().matching("x");
    let found = crate::RecordsService::search(&Bare, &id, "seats", &collection, query).await;
    assert_eq!(found.expect_err("none").code, codes::UNAVAILABLE);
}

/// Review 51, BB7. A hook on entities may not read `content:visible`, which its own answer
/// decides. It may ask another package, and that one is told: it may not either.
#[tokio::test]
async fn attack_a_hook_on_entities_does_not_ask_through_another_package() {
    for entity_hook in [true, false] {
        let mut guest = tickets();
        guest.origin.entity_hook = entity_hook;
        let _ = ask!(guest, "events", EVENT);
        let nested = guest.host.nested_calls();
        let [call] = nested.as_slice() else {
            panic!("one call goes on: {nested:?}");
        };
        assert_eq!(call.entity_hook, entity_hook, "the mark goes along");
    }
}

/// Review 51, BB15. What a piece that is drawn to be kept asks of another package answers nobody,
/// and is charged as the piece is: to the anonymous share, not to administrators and jobs.
#[tokio::test]
async fn attack_a_nested_call_is_charged_to_the_class_of_the_outermost() {
    for class in [PrincipalClass::Anonymous, PrincipalClass::System] {
        let mut guest = tickets();
        guest.origin.scope = None;
        guest.origin.class = Some(class);
        let _ = ask!(guest, "events", EVENT);
        let nested = guest.host.nested_calls();
        let [call] = nested.as_slice() else {
            panic!("one call goes on: {nested:?}");
        };
        assert_eq!(call.charged_to(), class);
    }
}
