//! Packages calling each other (interface 0.3) through two real guests, `events` and `tickets`
//! (`examples/plugins`): actions both ways, a filter, a piece of one in a document of the other,
//! and what each of them may not do.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use corlith_db::Db;
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::disable;
use corlith_kernel::plugin_packages::{MAX_SLOTS, Slots, Viewer, slots};
use corlith_plugin::packages::{ActionCall, CallFrom};
use corlith_plugin::ui::UiNode;
use corlith_plugin::{
    NestedCall, PieceCache, PluginPrincipal, PluginRequest, RequestScope, UiDocument,
};
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

async fn start(ctx: &AppContext, guest: &str) {
    let package = package_of(guest, guest, "1.0.0", |manifest| manifest);
    install_and_enable(ctx, guest, &package).await;
}

/// Both guests, with one event of two seats.
async fn fair(ctx: &AppContext) {
    start(ctx, "events").await;
    start(ctx, "tickets").await;
    let event = json!({ "do": "add", "id": "fete", "event": { "title": "Summer fête", "place": "Town hall", "seats": 2 } });
    done(ctx, "events", event).await;
    let seats = json!({ "do": "open", "event": "fete", "left": 2 });
    done(ctx, "tickets", seats).await;
}

fn ask(of: &str, action: &str, payload: Value) -> Value {
    json!({ "do": "ask", "of": of, "action": action, "payload": payload })
}

fn sale(seats: i64, number: &str) -> Value {
    let sale = json!({ "event": "fete", "seats": seats, "number": number });
    ask("tickets", "sell", sale)
}

#[corlith_db::test]
async fn two_packages_work_together_each_with_its_own_records(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    fair(ctx).await;
    let left = || async { done(ctx, "tickets", json!({"do": "left", "event": "fete"})).await };
    let sold = || async { done(ctx, "tickets", json!({"do": "sold"})).await };

    // Events asks tickets, which writes its own records, not those of the caller.
    assert_eq!(done(ctx, "events", sale(1, "A1")).await, json!({"left": 1}));
    // Tickets asks events.
    let described = ask("events", "describe", json!({ "event": "fete" }));
    assert_eq!(
        done(ctx, "tickets", described).await,
        json!({ "title": "Summer fête", "seats": 2 })
    );
    // The same sale again, and one of more seats than there are: neither half of it happens.
    assert_eq!(refused(ctx, "events", sale(1, "A1")).await, "conflict");
    assert_eq!(refused(ctx, "events", sale(2, "A2")).await, "conflict");
    assert_eq!((left().await, sold().await), (json!(1), json!(1)));
    // Two at once for the last seat.
    let both = together(
        ["B1", "B2"]
            .map(|number| tell(ctx, "events", sale(1, number)))
            .into_iter(),
    )
    .await;
    let won = both.iter().filter(|answer| answer.get("ok").is_some());
    assert_eq!(won.count(), 1, "{both:?}");
    assert_eq!((left().await, sold().await), (json!(0), json!(2)));
    // What the callee finds wrong reaches the caller in its words.
    let none = ask("events", "describe", json!({ "event": "nothing" }));
    let answer = tell(ctx, "tickets", none).await;
    assert_eq!(answer["error"], "not_found");
}

#[corlith_db::test]
async fn a_caller_is_who_the_host_says_and_gets_what_it_is_offered(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    fair(ctx).await;

    // A claim to be somebody else is a value like any other.
    let forged = json!({ "claim": { "kind": "host", "feature": "guest_moved" }});
    assert_eq!(
        done(ctx, "events", ask("tickets", "who", forged)).await,
        json!({ "from": { "kind": "package", "id": "events" } })
    );
    // An action for another package, one that does not exist and a filter's name: one answer.
    for action in ["secret", "nothing", "price"] {
        let answer = tell(ctx, "tickets", ask("events", action, json!({}))).await;
        assert_eq!(answer["error"], "capability_denied", "{action}");
        assert!(!answer.to_string().contains("cashier"), "{answer}");
    }
    // Neither more nor less nor anything else than the declared shape reaches the callee.
    for payload in [
        json!({}),
        json!({ "event": "fete", "seats": 1, "number": "C1", "free": true }),
        json!({ "event": "fete", "seats": "1", "number": "C1" }),
    ] {
        let code = refused(ctx, "events", ask("tickets", "sell", payload)).await;
        assert_eq!(code, "invalid");
    }
    // A package the manifest does not name, itself, and no package at all.
    for of in ["clerk", "events", "Not An Id"] {
        let code = refused(ctx, "events", ask(of, "describe", json!({}))).await;
        assert!(
            matches!(code.as_str(), "capability_denied" | "invalid"),
            "{of}: {code}"
        );
    }
    // Back to who asked, through another.
    let back = json!({ "of": "events", "action": "describe", "payload": { "event": "fete" } });
    assert_eq!(
        done(ctx, "events", ask("tickets", "relay", back)).await,
        json!({ "answer": { "error": "capability_denied" } })
    );
}

/// The tickets as package `name`, which may call `next`.
async fn link(ctx: &AppContext, name: &str, next: &str) {
    let package = package_of("tickets", name, "1.0.0", |manifest| {
        manifest
            .replace("package:call:events", &format!("package:call:{next}"))
            .replace("{ events = \"^1.0\" }", &format!("{{ {next} = \"^1.0\" }}"))
            .replace(
                "name = \"tickets.piece\"",
                &format!("name = \"{name}.piece\""),
            )
            .replace(
                "[[filter_handlers]]\npackage = \"events\"\nfilter = \"price\"\n",
                "",
            )
    });
    install_and_enable(ctx, name, &package).await;
}

fn relay(of: &str, action: &str, payload: Value) -> Value {
    json!({ "of": of, "action": action, "payload": payload })
}

#[corlith_db::test]
async fn calls_go_three_packages_deep_and_no_deeper(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    start(ctx, "events").await;
    for (name, next) in [
        ("tickets", "second"),
        ("second", "third"),
        ("third", "fourth"),
    ] {
        link(ctx, name, next).await;
    }
    let claim = json!({ "claim": null });
    let three = relay("second", "who", claim.clone());
    assert_eq!(
        done(ctx, "events", ask("tickets", "relay", three)).await,
        json!({ "answer": { "from": { "kind": "package", "id": "tickets" } } })
    );
    let four = relay("second", "relay", relay("third", "who", claim));
    assert_eq!(
        done(ctx, "events", ask("tickets", "relay", four)).await,
        json!({ "answer": { "answer": { "error": "capability_denied" } } })
    );
}

#[corlith_db::test]
async fn a_nested_call_has_what_is_left_of_the_first_ones_time(db: Db) {
    const LIMIT: Duration = Duration::from_secs(4);
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.plugins.call_timeout_ms = LIMIT.as_millis() as u64)
    })
    .await;
    let ctx = app.context();
    start(ctx, "events").await;
    link(ctx, "tickets", "second").await;
    link(ctx, "second", "third").await;
    let endless = relay("second", "misbehave", json!({ "how": "loop" }));
    let request = PluginRequest {
        method: "POST".into(),
        path: "call".into(),
        body: ask("tickets", "relay", endless).to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from(["plugin.events.call".to_owned()]),
        },
        ..PluginRequest::default()
    };
    let started = Instant::now();
    let answer = ctx.plugins.handle_request(&id("events"), request).await;
    // One time for all three, not one each.
    assert!(started.elapsed() < LIMIT * 2, "{:?}", started.elapsed());
    if let Ok(answer) = answer {
        // The first may just have had the time to say so.
        let text = String::from_utf8_lossy(&answer.body).into_owned();
        assert!(text.contains("unavailable"), "{text}");
    }
    // Asked with no time left, a callee is not even started.
    let late = NestedCall {
        callee: id("tickets"),
        name: "who".into(),
        call: ActionCall {
            from: CallFrom::Package {
                id: "events".into(),
            },
            payload: json!({ "claim": null }),
        },
        chain: vec![id("events")],
        scope: None,
        entity_hook: false,
        class: None,
        deadline: Instant::now(),
    };
    let late = ctx.plugins.manager().run_action(late).await;
    let error = late.expect_err("too late").to_string();
    assert!(error.contains("deadline"), "{error}");
    // Nobody is worse off for it.
    let who = ask("tickets", "who", json!({ "claim": null }));
    done(ctx, "events", who).await;
}

#[corlith_db::test]
async fn a_callee_that_breaks_harms_nobody_and_tells_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    fair(ctx).await;
    let how = |how: &str| ask("tickets", "misbehave", json!({ "how": how }));
    assert_eq!(refused(ctx, "events", how("conflict")).await, "conflict");
    for broken in ["shape", "crash"] {
        let answer = tell(ctx, "events", how(broken)).await;
        assert_eq!(answer["error"], "unavailable", "{broken}");
        let told = answer.to_string();
        assert!(
            !told.contains("on fire") && !told.contains("wasm"),
            "{told}"
        );
    }
    assert_eq!(done(ctx, "events", sale(1, "A1")).await, json!({"left": 1}));
}

#[corlith_db::test]
async fn a_package_that_is_not_there_or_not_granted_is_no_accident(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    // Alone: the dependency is optional.
    start(ctx, "events").await;
    let who = || ask("tickets", "who", json!({ "claim": null }));
    assert_eq!(refused(ctx, "events", who()).await, "unavailable");
    let handlers = json!({ "do": "handlers", "filter": "price" });
    assert_eq!(done(ctx, "events", handlers.clone()).await, json!([]));

    start(ctx, "tickets").await;
    done(ctx, "events", who()).await;
    assert_eq!(
        done(ctx, "events", handlers.clone()).await,
        json!([{ "package": "tickets" }])
    );
    let operator = Actor::testing_operator();
    disable(ctx, &operator, None, &id("tickets"), None)
        .await
        .expect("disables");
    assert_eq!(refused(ctx, "events", who()).await, "unavailable");
    assert_eq!(done(ctx, "events", handlers).await, json!([]));
}

#[corlith_db::test]
async fn versions_out_of_range_and_callers_without_the_capability_are_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let events = package_of("events", "events", "1.0.0", |manifest| {
        manifest.replace(", \"package:call:tickets\"", "")
    });
    install_and_enable(ctx, "events", &events).await;
    let new = package_of("tickets", "tickets", "2.0.0", |manifest| manifest);
    install_and_enable(ctx, "tickets", &new).await;
    let who = ask("tickets", "who", json!({ "claim": null }));
    // Not asked for, so never granted, whatever runs.
    assert_eq!(refused(ctx, "events", who).await, "capability_denied");
    // Granted, but events works with 1.x only: a third package under its rules.
    let other = package_of("events", "bazaar", "1.0.0", |manifest| manifest);
    install_and_enable(ctx, "bazaar", &other).await;
    let who = ask("tickets", "who", json!({ "claim": null }));
    assert_eq!(refused(ctx, "bazaar", who).await, "unavailable");
}

#[corlith_db::test]
async fn a_filter_is_answered_in_turn_and_its_owner_decides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    fair(ctx).await;
    let price = |event: &str| json!({ "do": "price", "event": event });
    assert_eq!(done(ctx, "events", price("fete")).await, json!(500));
    // An answer above what the owner accepts, and one of another shape, are dropped.
    assert_eq!(done(ctx, "events", price("greedy")).await, json!(1_000));
    assert_eq!(done(ctx, "events", price("odd")).await, json!(1_000));
    // A second package, asked first: each sees what the one before it made of the value.
    let resale = package_of("tickets", "resale", "1.0.0", |manifest| {
        manifest
            .replace("name = \"tickets.piece\"", "name = \"resale.piece\"")
            .replace("filter = \"price\"", "filter = \"price\"\npriority = -5")
    });
    install_and_enable(ctx, "resale", &resale).await;
    let handlers = json!({ "do": "handlers", "filter": "price" });
    assert_eq!(
        done(ctx, "events", handlers).await,
        json!([{ "package": "resale" }, { "package": "tickets" }])
    );
    assert_eq!(done(ctx, "events", price("fete")).await, json!(250));
}

fn buy(settings: Value) -> UiNode {
    let settings = serde_json::from_value(settings).expect("an object");
    UiNode::Piece {
        package: "tickets".into(),
        piece: "buy".into(),
        settings,
    }
}

fn texts(slots: &Slots) -> String {
    serde_json::to_string(
        slots
            .0
            .iter()
            .map(|slot| &slot.document)
            .collect::<Vec<_>>()
            .as_slice(),
    )
    .expect("JSON")
}

#[corlith_db::test]
async fn a_piece_of_one_package_is_drawn_in_a_document_of_another(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let events = package_of("events", "events", "1.0.0", |manifest| {
        format!("{manifest}\n[[slots]]\npackage = \"tickets\"\npiece = \"mine\"\n")
    });
    install_and_enable(ctx, "events", &events).await;
    let viewer = Viewer {
        page: json!({ "kind": "page", "path": "/fete", "language": "en" }),
        scope: RequestScope {
            account: Some("ada".into()),
            admin: true,
            changes: true,
            handle: None,
        },
        roles: BTreeSet::from(["member".to_owned()]),
    };
    let events = id("events");
    let document = UiDocument::new("Fête")
        .push(UiNode::section(None, vec![buy(json!({ "event": "fete" }))]))
        .push(buy(json!({ "event": "fete" })));

    // Nothing, not an error, until the package runs.
    let none = slots(ctx, &events, &document, &viewer)
        .await
        .expect("drawn");
    assert_eq!(none, Slots::default());
    start(ctx, "tickets").await;
    let drawn = slots(ctx, &events, &document, &viewer)
        .await
        .expect("drawn");
    assert_eq!(drawn.0.len(), 1, "the same piece is drawn once");
    let text = texts(&drawn);
    assert!(
        text.contains("Buy fete on /fete") && text.contains("inside"),
        "{text}"
    );
    assert!(drawn.0[0].document.slots().is_empty(), "{text}");
    assert!(drawn.cacheable() && !text.contains("ada"));
    let given = BTreeMap::from([("event".to_owned(), json!("fete"))]);
    assert_eq!(drawn.at("tickets", "buy", &given), Some(&drawn.0[0]));
    assert_eq!(drawn.at("tickets", "buy", &BTreeMap::new()), None);

    // Settings the piece does not take, or lacks, leave it out.
    for settings in [
        json!({}),
        json!({ "event": 1 }),
        json!({ "event": "fete", "x": 1 }),
    ] {
        let document = UiDocument::new("Fête").push(buy(settings));
        let none = slots(ctx, &events, &document, &viewer)
            .await
            .expect("drawn");
        assert!(none.0.is_empty());
    }
    // One drawn for this visitor hears who they are, and the page is not kept.
    let document = UiDocument::new("Fête").push(UiNode::piece("tickets", "mine"));
    let mine = slots(ctx, &events, &document, &viewer)
        .await
        .expect("drawn");
    assert!(texts(&mine).contains("ada") && !mine.cacheable());
    assert_eq!(mine.0[0].cache, PieceCache::None);
    // A piece the manifest names no slot for.
    let document = UiDocument::new("Fête").push(UiNode::piece("tickets", "refunds"));
    assert!(slots(ctx, &events, &document, &viewer).await.is_err());
    // No more than so many.
    let many = (0..=MAX_SLOTS).fold(UiDocument::new("Fête"), |document, n| {
        document.push(buy(json!({ "event": n.to_string() })))
    });
    let many = slots(ctx, &events, &many, &viewer).await.expect("drawn");
    assert_eq!(many.0.len(), MAX_SLOTS);
}

#[corlith_db::test]
async fn records_are_found_by_words_and_changed_together(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    fair(ctx).await;
    let put = |id: &str, title: &str| json!({ "op": "put", "collection": "events", "id": id, "value": { "title": title, "seats": 5 } });
    let batch = |changes: Value| json!({ "do": "batch", "changes": changes });
    let find = |words: &str| {
        let query = json!({ "do": "find", "words": words });
        async move {
            let page = done(ctx, "events", query).await;
            let items = page["items"].as_array().expect("items").clone();
            items
                .iter()
                .map(|item| item["id"].as_str().expect("id").to_owned())
                .collect::<Vec<_>>()
        }
    };
    done(
        ctx,
        "events",
        batch(json!([
            put("ball", "Winter ball"),
            put("run", "Winter run")
        ])),
    )
    .await;
    assert_eq!(find("WINTER").await, ["ball", "run"]);
    assert_eq!(find("wint r").await, ["run"]);
    // Over two fields; the middle of a word is not its start.
    assert_eq!(find("hall fêt").await, ["fete"]);
    assert!(find("inter").await.is_empty());
    // All or nothing, and a replaced or deleted record's words go with it.
    let taken = json!({ "op": "delete", "collection": "events", "id": "run", "expected": 999 });
    let half = batch(json!([put("ball", "Spring ball"), taken]));
    assert_eq!(refused(ctx, "events", half).await, "conflict");
    assert!(find("spring").await.is_empty());
    let gone = json!({ "op": "delete", "collection": "events", "id": "run" });
    let change = json!({ "op": "increment", "collection": "events", "id": "ball", "change": { "field": "seats", "by": -2 } });
    let whole = batch(json!([put("ball", "Spring ball"), gone, change]));
    let answer = done(ctx, "events", whole).await;
    assert_eq!(answer[1], json!({ "op": "delete", "existed": true }));
    assert_eq!(answer[2], json!({ "op": "increment", "value": 3 }));
    assert!(find("winter").await.is_empty());
    assert_eq!(find("spring").await, ["ball"]);
    // Only its own collections, and never another package's.
    let theirs = json!({ "op": "delete", "collection": "seats", "id": "fete" });
    assert_eq!(
        refused(ctx, "events", batch(json!([theirs]))).await,
        "invalid"
    );
}
