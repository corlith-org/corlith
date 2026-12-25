//! A test fixture: `POST manage` (administration) carries
//! `{"do": "<what>", …}` and answers `{"ok": …}` or `{"error": "<code>", "message": "…"}`.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::serde::de::DeserializeOwned;
use corlith_plugin_sdk::{serde_json, site};

#[derive(Default)]
struct Warden;

fn part<T: DeserializeOwned>(call: &Value, key: &str) -> Result<T> {
    Ok(serde_json::from_value(call[key].clone())?)
}

fn text<'a>(call: &'a Value, key: &str) -> &'a str {
    call[key].as_str().unwrap_or_default()
}

fn perform(call: &Value) -> Result<Value> {
    Ok(match text(call, "do") {
        "gate" => json!(site::set_gate(&part::<Vec<_>>(call, "rules")?)?),
        "link" => json!(site::set_short_link(&part(call, "link")?)?),
        "sitemap" => json!(site::set_sitemap(&part::<Vec<site::SitemapPage>>(
            call, "pages"
        )?)?),
        "unlink" => json!(site::remove_short_link(text(call, "path"))?),
        "crash" => panic!("told to"),
        other => return Err(Error::invalid(format!("not known: {other}"))),
    })
}

impl Plugin for Warden {
    fn on_request(&self, request: Request) -> Result<Response> {
        if request.path == "page" {
            return Response::ui(UiDocument::new("The warden's page"));
        }
        Response::json(&match perform(&request.json()?) {
            Ok(done) => json!({ "ok": done }),
            Err(error) => json!({ "error": error.code, "message": error.message }),
        })
    }
}

register_plugin!(Warden);
