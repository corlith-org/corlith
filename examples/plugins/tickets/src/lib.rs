//! A test fixture: `POST call` carries `{"do": "<what>", …}` and the answer is `{"ok": …}` or
//! `{"error": "<code>", "message": "…"}`.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::records::{self, Change, Increment};

#[derive(Default)]
struct Tickets;

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

fn perform(call: &Value) -> Result<Value> {
    Ok(match text(call, "do") {
        "open" => json!(store::put(
            "seats",
            text(call, "event"),
            &json!({ "left": call["left"] })
        )?),
        "left" => store::get::<Value>("seats", text(call, "event"))?
            .map_or(Value::Null, |seats| seats.value["left"].clone()),
        "sold" => json!(store::query("tickets", &records::Query::new())?.items.len()),
        "ask" => package::call(text(call, "of"), text(call, "action"), &call["payload"])?,
        other => return Err(Error::invalid(format!("not known: {other}"))),
    })
}

fn sell(sale: &Value) -> Result<Value> {
    let event = text(sale, "event");
    let seats = sale["seats"].as_i64().unwrap_or_default();
    if seats < 1 {
        return Err(Error::invalid("at least one seat"));
    }
    store::batch(&[
        Change::Put {
            collection: "tickets".into(),
            id: text(sale, "number").into(),
            value: json!({ "event": event, "number": sale["number"] }),
            expected: Some(records::ABSENT),
        },
        Change::Increment {
            collection: "seats".into(),
            id: event.into(),
            change: Increment::new("left", -seats).floor(0),
        },
    ])?;
    let left = store::get::<Value>("seats", event)?
        .map_or(Value::Null, |seats| seats.value["left"].clone());
    Ok(json!({ "left": left }))
}

fn piece(input: &Value) -> UiDocument {
    match text(input, "name") {
        "buy" => UiDocument::new("Buy")
            .push(UiNode::text(format!(
                "{} {} on {}",
                text(&input["settings"], "label"),
                text(&input["settings"], "event"),
                text(&input["page"], "path"),
            )))
            // Left out by the host: pieces do not hold pieces.
            .push(UiNode::section(
                None,
                vec![UiNode::text("inside"), UiNode::piece("tickets", "buy")],
            )),
        _ => UiDocument::new("Mine").push(UiNode::text(format!("for {}", input["visitor"]))),
    }
}

impl Plugin for Tickets {
    fn on_request(&self, request: Request) -> Result<Response> {
        Response::json(&match perform(&request.json()?) {
            Ok(done) => json!({ "ok": done }),
            Err(error) => json!({ "error": error.code, "message": error.message }),
        })
    }

    fn on_hook(&self, _hook: &str, payload: Value) -> Result<Value> {
        Ok(json!(piece(&payload)))
    }

    fn on_action(&self, name: &str, from: package::CallFrom, payload: Value) -> Result<Value> {
        match name {
            "sell" => sell(&payload),
            "who" => Ok(json!({ "from": from })),
            "relay" => {
                let (of, action) = (text(&payload, "of"), text(&payload, "action"));
                let answer = package::call::<_, Value>(of, action, &payload["payload"])
                    .unwrap_or_else(|error| json!({ "error": error.code }));
                Ok(json!({ "answer": answer }))
            }
            _ => match text(&payload, "how") {
                "shape" => Ok(json!({ "fine": "yes", "more": 1 })),
                "loop" => loop {
                    std::hint::spin_loop();
                },
                "conflict" => Err(Error::new(Error::CONFLICT, "somebody was faster")),
                _ => panic!("the till is on fire at /srv/tickets"),
            },
        }
    }

    fn on_filter(&self, _owner: &str, _filter: &str, payload: Value) -> Result<Value> {
        // Half price, except where it asks for more than the owner accepts.
        let cents = payload["cents"].as_i64().unwrap_or_default();
        Ok(match text(&payload, "event") {
            "greedy" => json!({ "cents": cents * 10 }),
            "odd" => json!({ "cents": "free" }),
            _ => json!({ "cents": cents / 2 }),
        })
    }
}

register_plugin!(Tickets);
