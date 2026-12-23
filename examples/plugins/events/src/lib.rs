//! A test fixture: `POST call` carries `{"do": "<what>", …}` and the answer is `{"ok": …}` or
//! `{"error": "<code>", "message": "…"}`.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::{records, serde_json};

#[derive(Default)]
struct Events;

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

/// What a ticket costs: other packages may lower it, never raise it or give money away.
fn price(event: &str) -> Result<i64> {
    let asked = json!({ "event": event, "cents": 1_000 });
    let agreed = package::filter("price", asked, |now: &Value, answer: Value| {
        let cents = answer["cents"].as_i64()?;
        (0..=now["cents"].as_i64()?)
            .contains(&cents)
            .then(|| json!({ "event": now["event"], "cents": cents }))
    })?;
    Ok(agreed["cents"].as_i64().unwrap_or_default())
}

fn perform(call: &Value) -> Result<Value> {
    Ok(match text(call, "do") {
        "add" => json!(store::put("events", text(call, "id"), &call["event"])?),
        "batch" => {
            let changes: Vec<store::Change> = serde_json::from_value(call["changes"].clone())?;
            json!(store::batch(&changes)?)
        }
        "find" => {
            let query = records::Query::new().matching(text(call, "words"));
            json!(store::query("events", &query)?)
        }
        "price" => json!(price(text(call, "event"))?),
        "handlers" => json!(package::handlers(text(call, "filter"))?),
        // Any action of any package, with any payload.
        "ask" => package::call(text(call, "of"), text(call, "action"), &call["payload"])?,
        other => return Err(Error::invalid(format!("not known: {other}"))),
    })
}

impl Plugin for Events {
    fn on_request(&self, request: Request) -> Result<Response> {
        Response::json(&match perform(&request.json()?) {
            Ok(done) => json!({ "ok": done }),
            Err(error) => json!({ "error": error.code, "message": error.message }),
        })
    }

    fn on_action(&self, name: &str, _from: package::CallFrom, payload: Value) -> Result<Value> {
        match name {
            "describe" => {
                let event = store::get::<Value>("events", text(&payload, "event"))?
                    .ok_or_else(|| Error::new(Error::NOT_FOUND, "no such event"))?;
                Ok(json!({ "title": event.value["title"], "seats": event.value["seats"] }))
            }
            _ => Ok(json!({ "word": "for the cashier only" })),
        }
    }
}

register_plugin!(Events);
