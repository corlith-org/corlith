//! A test fixture: `POST call` carries `{"do": "<what>", …}` and the answer is `{"ok": …}` or
//! `{"error": "<code>", "message": "…"}`. `GET look` tries what a mere look may not do.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::serde::de::DeserializeOwned;
use corlith_plugin_sdk::{personal, records, serde_json};

#[derive(Default)]
struct Desk;

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

fn part<T: DeserializeOwned>(call: &Value, key: &str) -> Result<T> {
    Ok(serde_json::from_value(call[key].clone())?)
}

fn number(call: &Value, key: &str) -> u64 {
    call[key].as_u64().unwrap_or_default()
}

fn log(what: &str, value: &Value) -> Result<()> {
    let mut at = store::query("log", &records::Query::new())?.items.len();
    let entry = json!({ "what": what, "value": value });
    // Another call may write at the same time: neither replaces the other's.
    while let Err(error) = store::create("log", &at.to_string(), &entry) {
        if error.code != Error::CONFLICT {
            return Err(error);
        }
        at += 1;
    }
    Ok(())
}

fn perform(call: &Value) -> Result<Value> {
    let id = text(call, "id");
    Ok(match text(call, "do") {
        "info" => json!(uploads::info(id)?),
        "read" => json!(uploads::read(
            id,
            number(call, "offset"),
            u32::try_from(number(call, "length")).unwrap_or(u32::MAX),
        )?),
        "keep" => json!(uploads::keep(id)?),
        "delete" => json!(uploads::delete(id)?),
        "promote" => json!(uploads::promote(id, &part(call, "file")?)?),
        "save_media" => json!(media::save(
            &part(call, "file")?,
            &part::<Vec<u8>>(call, "bytes")?
        )?),
        "deliver" => json!(mail::deliver(&part(call, "delivery")?)?),
        "guest" => json!(visitor::guest()?),
        "guest_or_new" => json!(visitor::guest_or_new()?),
        "remember" => json!(visitor::remember(
            text(call, "key"),
            u32::try_from(number(call, "days")).unwrap_or(u32::MAX),
        )?),
        "remembered" => json!(visitor::is_remembered(text(call, "key"))?),
        "signals" => json!(visitor::signals()?),
        "listed" => json!(visitor::is_listed("blocked")?),
        "address" => json!(visitor::address()?),
        "contact" => json!(visitor::contact()?),
        "grant" => json!(files::grant(&part(call, "grant")?)?),
        "revoke" => json!(files::revoke(id)?),
        "note" => json!(store::put("log", id, &call["value"])?),
        "write" => json!(store::put("book", id, &call["value"])?),
        "keep_value" => json!(kv::set_json(text(call, "key"), &call["value"])?),
        "refuse" => json!(store::put("log", "refuse", &json!({}))?),
        "log" => json!(
            store::query("log", &records::Query::new())?
                .items
                .into_iter()
                .map(|item| item.value)
                .collect::<Vec<_>>()
        ),
        other => return Err(Error::invalid(format!("not known: {other}"))),
    })
}

/// The `next` behind the last line of the book.
const END: &str = "values";

/// The keys of what is kept about `person`: under their address and their ids.
fn keys_of(person: &personal::Person) -> Result<Vec<String>> {
    let mut keys = Vec::new();
    for whose in [&person.address]
        .into_iter()
        .chain(&person.accounts)
        .chain(&person.guests)
    {
        keys.extend(kv::list(&format!("{whose}:"))?);
    }
    Ok(keys)
}

/// Tell or erase what is kept about a person, unless the value `personal` says to do it badly.
fn about(hook: &str, payload: Value) -> Result<Value> {
    let person: personal::Person = serde_json::from_value(payload.clone())?;
    match kv::get_json::<String>("personal")?.as_deref() {
        Some("fail") => return Err(Error::plugin("not now")),
        Some("stall") => loop {
            std::hint::spin_loop();
        },
        Some("echo") => return Ok(payload),
        Some("lie") => {
            return Ok(json!(personal::Erased {
                erased: 1,
                ..Default::default()
            }));
        }
        Some(how @ ("round" | "endless" | "trip" | "wide" | "heavy")) => {
            return goes_on(how, person.next.as_deref());
        }
        Some("loud") => return Ok(json!({ "found": [], "erased": 0, "left": loud() })),
        Some("blank") => return Ok(json!({ "erased": 0, "left": ["\u{202e}\n"] })),
        _ => {}
    }
    if person.next.as_deref() != Some(END)
        && let Some(part) = lines(hook, &person)?
    {
        return Ok(part);
    }
    let keys = keys_of(&person)?;
    if hook.ends_with(personal::EXPORT) {
        let mut found = Vec::new();
        for key in &keys {
            found.push(json!({ key.as_str(): kv::get_json::<Value>(key)? }));
        }
        return Ok(json!(personal::Found { found, next: None }));
    }
    for key in &keys {
        kv::delete(key)?;
    }
    Ok(json!(personal::Erased {
        erased: keys.len() as u64,
        ..Default::default()
    }))
}

/// Answers that never come to a proper end.
fn goes_on(how: &str, next: Option<&str>) -> Result<Value> {
    let at = next.map_or(Ok(0), str::parse::<u64>).unwrap_or_default();
    let next = match how {
        "round" => "again".to_owned(),
        "wide" => "9".repeat(personal::MAX_NEXT_BYTES + 1),
        "trip" if at == 1 => return Err(Error::plugin("tripped")),
        _ => (at + 1).to_string(),
    };
    let found = if how == "heavy" {
        "x".repeat(900_000)
    } else {
        format!("part {at}")
    };
    Ok(json!({ "found": [found], "erased": 1, "next": next }))
}

/// More than anybody wants to read, and not nicely said.
fn loud() -> Vec<String> {
    let mut left = vec![
        " <b>Forged</b>\n\u{1b}[31mDone\u{202e}: \u{200b}all gone ".to_owned(),
        "long ".repeat(1_000),
    ];
    left.extend((0..200).map(|at| format!("shout {at}")));
    left
}

/// One line of the book that names the person, one call for each; `None` after the last. A line
/// that says `keep` cannot be erased yet.
fn lines(hook: &str, person: &personal::Person) -> Result<Option<Value>> {
    let query = records::Query::new().limit(1).after(person.next.clone());
    let page = store::query("book", &query)?;
    let (mut found, mut erased, mut left) = (Vec::new(), 0, Vec::new());
    for line in page.items {
        if !line.value.to_string().contains(&person.address) {
            continue;
        }
        if hook.ends_with(personal::EXPORT) {
            found.push(line.value);
        } else if line.value["keep"] == json!(true) {
            left.push(format!("Line {} is in use: choose another.", line.id));
        } else {
            store::delete("book", &line.id)?;
            erased += 1;
        }
    }
    if page.next.is_none() && found.is_empty() && erased == 0 && left.is_empty() {
        return Ok(None);
    }
    let next = page.next.or_else(|| Some(END.to_owned()));
    Ok(Some(if hook.ends_with(personal::EXPORT) {
        json!(personal::Found { found, next })
    } else {
        json!(personal::Erased { erased, left, next })
    }))
}

fn answer(done: Result<Value>) -> Value {
    match done {
        Ok(done) => json!({ "ok": done }),
        Err(error) => json!({ "error": error.code, "message": error.message }),
    }
}

impl Plugin for Desk {
    fn on_request(&self, request: Request) -> Result<Response> {
        match request.path.as_str() {
            "look" => Response::json(&json!({
                "guest": answer(visitor::guest().map(|id| json!(id))),
                "new": answer(visitor::guest_or_new().map(|id| json!(id))),
                "remember": answer(visitor::remember("poll", 5).map(|()| Value::Null)),
            })),
            "call" => Response::json(&answer(perform(&request.json()?))),
            sent => {
                log("sent", &json!(sent))?;
                Response::json(&json!({ "ok": "sent" }))
            }
        }
    }

    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
        if hook.ends_with(personal::EXPORT) || hook.ends_with(personal::ERASE) {
            return about(hook, payload);
        }
        log(hook, &payload)?;
        Ok(payload)
    }

    fn on_action(&self, name: &str, from: package::CallFrom, payload: Value) -> Result<Value> {
        // A desk that is told to refuse does so until it is told otherwise.
        if store::get::<Value>("log", "refuse")?.is_some() {
            store::delete("log", "refuse")?;
            return Err(Error::plugin("not now"));
        }
        log(name, &json!({ "from": from, "payload": payload }))?;
        Ok(json!({}))
    }
}

register_plugin!(Desk);
