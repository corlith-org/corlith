//! A test fixture: `POST call` carries `{"do": "<service>", …}` and the answer is the
//! service's result, `{"ok": …}` or `{"error": "<code>"}`. It keeps every `mail.result`.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::serde::de::DeserializeOwned;
use corlith_plugin_sdk::{connection, links, serde_json};

#[derive(Default)]
struct Courier;

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

fn part<T: DeserializeOwned>(call: &Value, key: &str) -> Result<T> {
    Ok(serde_json::from_value(call[key].clone())?)
}

fn answered(response: http::Response) -> Value {
    json!({
        "status": response.status,
        "body": String::from_utf8_lossy(&response.body),
    })
}

fn asked(call: &Value) -> http::Request {
    http::Request {
        method: "GET".to_owned(),
        url: text(call, "url").to_owned(),
        headers: match call["header"].as_str() {
            Some(name) => vec![(name.to_owned(), "mine".to_owned())],
            None => Vec::new(),
        },
        body: Vec::new(),
    }
}

fn perform(call: &Value) -> Result<Value> {
    Ok(match text(call, "do") {
        "deliver" => json!(mail::deliver(&part(call, "delivery")?)?),
        "senders" => json!(mail::senders()?),
        "results" => {
            json!(store::get::<Value>("results", text(call, "message"))?.map(|found| found.value))
        }
        "state" => json!(connection::state("calendar")?),
        "fetch" => answered(connection::fetch("calendar", &asked(call))?),
        "configured" => answered(http::fetch_configured("shop", &asked(call))?),
        "import" => json!(media::import(text(call, "url"), &part(call, "file")?)?),
        "read" => json!(media::read(text(call, "id"), 100)?.len()),
        "links" => json!(links::query(&part(call, "query")?)?),
        "recheck" => json!(links::recheck("content", text(call, "id"))?),
        other => return Err(Error::invalid(format!("no such service: {other}"))),
    })
}

impl Plugin for Courier {
    fn on_request(&self, request: Request) -> Result<Response> {
        let answer = match perform(&request.json()?) {
            Ok(done) => json!({ "ok": done }),
            Err(error) => json!({ "error": error.code, "message": error.message }),
        };
        Response::json(&answer)
    }

    fn on_hook(&self, _hook: &str, payload: Value) -> Result<Value> {
        for result in payload["events"].as_array().into_iter().flatten() {
            store::put("results", text(result, "message"), result)?;
        }
        Ok(payload)
    }
}

register_plugin!(Courier);
