//! A test fixture: `POST call` carries `{"do": "<service>", …}` and the answer is the
//! service's result, `{"ok": …}` or `{"error": "<code>"}`. `GET look` and the job `late` do
//! what the record `kept/call` says, to try from there what only a person's request may do.

use corlith_plugin_sdk::packages::{CallFrom, HostFeature};
use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::serde::de::DeserializeOwned;
use corlith_plugin_sdk::serde_json;

#[derive(Default)]
struct Scribe;

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

fn part<T: DeserializeOwned>(call: &Value, key: &str) -> Result<T> {
    Ok(serde_json::from_value(call[key].clone())?)
}

fn perform(call: &Value) -> Result<Value> {
    let id = text(call, "id");
    let kind = call["type"].as_str().unwrap_or("content");
    Ok(match text(call, "do") {
        "info" => json!(corlith_plugin_sdk::site::info()?),
        "get" => json!(items::get(kind, id, &part(call, "options")?)?),
        "at" => json!(items::at(
            kind,
            text(call, "path"),
            &part(call, "options")?
        )?),
        "query" => json!(items::query(kind, &part(call, "query")?)?),
        "save" => json!(items::save(kind, &part(call, "item")?)?),
        "delete" => json!(items::delete(kind, id, &part(call, "options")?)?),
        "translate" => json!(items::translate(kind, id, &part(call, "translation")?)?),
        "order" => json!(items::set_order(kind, &part(call, "order")?)?),
        "preview" => json!(items::preview(kind, id, text(call, "until"))?),
        "withdraw" => json!(items::withdraw_preview(id)?),
        "viewable" => json!(items::viewable(part(call, "items")?)?),
        "sees" => json!(items::viewable_by(
            text(call, "account"),
            part(call, "items")?
        )?),
        "sees_latest" => {
            json!(items::latest_viewable_by(
                text(call, "account"),
                part(call, "items")?
            )?)
        }
        "name" => json!(match call["reader"].as_str() {
            Some(reader) => visitor::account_name_for(text(call, "account"), reader)?,
            None => visitor::account_name(text(call, "account"))?,
        }),
        "picture" => json!(items::save_media_as_visitor(
            &part(call, "file")?,
            &part::<Vec<u8>>(call, "bytes")?
        )?),
        "keep" => json!(store::put("kept", "call", &call["call"])?),
        "asked" => json!(store::get::<Value>("kept", "asked")?.map(|found| found.value)),
        "kept" => json!(store::get::<Value>("kept", "answer")?.map(|found| found.value)),
        "later" => json!(jobs::enqueue("late", &json!({}), &Default::default())?),
        other => return Err(Error::invalid(format!("no such service: {other}"))),
    })
}

fn answer(call: &Value) -> Value {
    match perform(call) {
        Ok(done) => json!({ "ok": done }),
        Err(error) => json!({ "error": error.code, "message": error.message }),
    }
}

fn kept() -> Result<Value> {
    Ok(store::get::<Value>("kept", "call")?.map_or(Value::Null, |found| found.value))
}

impl Plugin for Scribe {
    fn on_request(&self, request: Request) -> Result<Response> {
        let call = match request.path.as_str() {
            "call" => request.json()?,
            "look" => kept()?,
            _ => return Ok(Response::not_found()),
        };
        Response::json(&answer(&call))
    }

    /// A piece of the titles a visitor sees, and what `kept/call` says from any other hook.
    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
        if hook.ends_with(".piece") {
            let found = items::query("content", &Default::default())?;
            let mut document = UiDocument::new("");
            for title in found.items.iter().filter_map(|item| item["title"].as_str()) {
                document = document.push(UiNode::text(title));
            }
            // What a test wrote behind its back tells whether it was asked anew.
            if let Ok(Some(mark)) = kv::get("mark") {
                document = document.push(UiNode::text(mark));
            }
            return Ok(json!(document));
        }
        store::put("kept", "answer", &answer(&kept()?))?;
        Ok(payload)
    }

    /// What it is given is kept, so a test sees what the host told it. Another package is answered
    /// with what `kept/call` says.
    fn on_action(&self, _name: &str, from: CallFrom, payload: Value) -> Result<Value> {
        let CallFrom::Host { feature } = from else {
            return Ok(answer(&kept()?));
        };
        let _ = store::put("kept", "asked", &payload);
        let page = |title: &str| UiDocument::new(title);
        Ok(match feature {
            HostFeature::Panel => json!({
                "document": page("Search result"),
                "proposals": [{ "field": "title", "label": "Shorter title", "value": "Short" }],
            }),
            HostFeature::Card => {
                let drawn = store::get::<Value>("kept", "drawn")?;
                let times = drawn
                    .and_then(|found| found.value["times"].as_u64())
                    .unwrap_or(0)
                    + 1;
                store::put("kept", "drawn", &json!({ "times": times }))?;
                let unit = config::get("unit")?;
                let unit = unit.as_ref().and_then(Value::as_str).unwrap_or_default();
                json!(page(format!("Drawn {times} {unit}").trim_end()))
            }
            HostFeature::ListColumn => {
                let ids = payload["ids"].as_array().cloned().unwrap_or_default();
                let cells = ids.iter().filter_map(Value::as_str).map(|id| (id, "good"));
                json!({ "cells": cells.collect::<std::collections::BTreeMap<_, _>>() })
            }
            // In the name of the person who chose the items.
            HostFeature::ListAction => {
                let ids = payload["ids"].as_array().cloned().unwrap_or_default();
                for id in ids.iter().filter_map(Value::as_str) {
                    let item = json!({ "as_visitor": true, "id": id, "title": "Checked" });
                    items::save("content", &serde_json::from_value(item)?)?;
                }
                json!({ "done": ids, "message": "Done" })
            }
            _ => return Err(Error::invalid("not asked of this package")),
        })
    }

    fn on_job(&self, _name: &str, _payload: Value) -> Result<()> {
        store::put("kept", "answer", &answer(&kept()?))?;
        Ok(())
    }
}

register_plugin!(Scribe);
