//! A test fixture: `POST call` carries `{"do": "<service>", …}` and the answer is the
//! service's result, `{"ok": …}` or `{"error": "<code>"}`. Its jobs count themselves in the
//! `runs` collection, then finish, fail or crash as their name says.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::records::{ABSENT, Increment};
use corlith_plugin_sdk::serde::de::DeserializeOwned;
use corlith_plugin_sdk::{serde_json, site};

#[derive(Default)]
struct Clerk;

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

fn part<T: DeserializeOwned>(call: &Value, key: &str) -> Result<T> {
    Ok(serde_json::from_value(call[key].clone())?)
}

/// A number nothing had before: two deliveries may hold the same events in the same places, and
/// what is kept of one must not take the place of the other.
fn fresh() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // Every `RandomState` has keys of its own, from the host's random numbers.
    std::hash::RandomState::new().build_hasher().finish()
}

fn perform(call: &Value) -> Result<Value> {
    let (collection, id) = (text(call, "in"), text(call, "id"));
    Ok(match text(call, "do") {
        "put" => match call["expected"].as_u64() {
            Some(expected) => json!(store::replace(collection, id, &call["value"], expected)?),
            None => json!(store::put(collection, id, &call["value"])?),
        },
        "create" => json!(store::replace(collection, id, &call["value"], ABSENT)?),
        "get" => match store::get::<Value>(collection, id)? {
            Some(found) => json!({ "value": found.value, "version": found.version }),
            None => Value::Null,
        },
        "delete" => json!(store::delete(collection, id)?),
        "query" => json!(store::query(collection, &part(call, "query")?)?),
        "aggregate" => json!(store::aggregate(collection, &part(call, "aggregate")?)?),
        "increment" => json!(store::increment(collection, id, &part(call, "change")?)?),
        "mail" => json!(mail::send(&part(call, "mail")?)?),
        "enqueue" => json!(jobs::enqueue(
            text(call, "name"),
            &call["payload"],
            &part(call, "options")?
        )?),
        "cancel" => json!(jobs::cancel(text(call, "key"))?),
        "media_get" => json!(media::get(id)?),
        "media_read" => json!(media::read(id, 800)?.len()),
        "media_query" => json!(media::query(&part(call, "query")?)?),
        "media_save" => json!(media::save(
            &part(call, "file")?,
            &part::<Vec<u8>>(call, "bytes")?
        )?),
        "media_update" => json!(media::update(id, &part(call, "patch")?)?),
        "meta_get" => json!(meta::get(text(call, "type"), id)?),
        "meta_set" => json!(meta::set(text(call, "type"), id, &part(call, "patch")?)?),
        "link" => json!(accounts::link(&part(call, "step")?)?),
        "short_link" => json!(site::set_short_link(&part(call, "link")?)?),
        "grant" => json!(accounts::grant(
            id,
            text(call, "role"),
            text(call, "until")
        )?),
        "revoke" => json!(accounts::revoke(id, text(call, "role"))?),
        other => return Err(Error::invalid(format!("no such service: {other}"))),
    })
}

/// Count one run of job `name`.
fn count(name: &str) -> Result<()> {
    if store::get::<Value>("runs", name)?.is_none() {
        let _ = store::create("runs", name, &json!({ "runs": 0, "running": 0 }));
    }
    store::increment("runs", name, &Increment::new("runs", 1))?;
    Ok(())
}

impl Plugin for Clerk {
    fn on_request(&self, request: Request) -> Result<Response> {
        // Where an unsubscribe address of the host leads.
        if let Some(who) = request.path.strip_prefix("leave/") {
            store::put("runs", &format!("left:{who}"), &json!({ "runs": 1 }))?;
            return Response::json(&json!({ "ok": true }));
        }
        if request.path != "call" {
            return Ok(Response::not_found());
        }
        let answer = match perform(&request.json()?) {
            Ok(done) => json!({ "ok": done }),
            Err(error) => json!({ "error": error.code, "message": error.message }),
        };
        Response::json(&answer)
    }

    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
        if hook.ends_with(".piece") {
            return Ok(json!(
                UiDocument::new("").push(UiNode::text("At your service"))
            ));
        }
        if hook == "page.viewed" {
            for (at, visit) in payload["visits"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let id = format!("{}-{at}-{:x}", text(visit, "at"), fresh());
                store::put("seen", &id, visit)?;
            }
        }
        if hook.ends_with(".pending_saved") || hook.ends_with(".inserted") {
            let event = if hook.ends_with(".inserted") {
                &payload["title"]
            } else {
                &payload
            };
            let told = json!({ "hook": hook, "event": event });
            store::put("told", text(&payload, "id"), &told)?;
        }
        for (at, event) in payload["events"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let told = json!({ "hook": hook, "event": event });
            store::put("told", &format!("{at}-{:x}", fresh()), &told)?;
        }
        Ok(payload)
    }

    fn on_job(&self, name: &str, payload: Value) -> Result<()> {
        count(name)?;
        match name {
            // The first run dies half way, as a component that hits a bug does.
            "crash_once" => {
                let runs = store::get::<Value>("runs", name)?.map(|found| found.value);
                assert!(
                    runs.is_some_and(|runs| runs["runs"].as_i64() > Some(1)),
                    "the first run crashes"
                );
                Ok(())
            }
            "fail" => Err(Error::plugin("it never works")),
            // At most one of these may run at a time: a second would be refused here.
            "alone" => {
                store::increment("runs", name, &Increment::new("running", 1).ceiling(1))?;
                store::increment("runs", name, &Increment::new("running", -1))?;
                Ok(())
            }
            _ => {
                store::put(
                    "runs",
                    &format!("{name}:payload"),
                    &json!({ "payload": payload }),
                )?;
                Ok(())
            }
        }
    }
}

register_plugin!(Clerk);
