//! A plugin built directly against the frozen previous interface
//! (`wit/frozen/plugin@0.1.0.wit`), without the SDK, as a pre-0.2 plugin would have been.
//! The host must keep running it unchanged while that interface version is supported.

wit_bindgen::generate!({
    path: "../../../wit/frozen/plugin@0.1.0.wit",
    world: "plugin",
});

use corlith::plugin::host;
use corlith::plugin::types::LogLevel;

struct Legacy;

fn error(code: &str, message: &str) -> PluginError {
    PluginError {
        code: code.to_owned(),
        message: message.to_owned(),
    }
}

impl Guest for Legacy {
    fn handle_hook(hook: String, payload: String) -> Result<String, PluginError> {
        match hook.as_str() {
            "legacy.echo" => {
                host::log(LogLevel::Info, "legacy hook called")?;
                let calls = host::kv_get("calls")?
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0)
                    + 1;
                host::kv_set("calls", &calls.to_string())?;
                Ok(format!(
                    "{{\"legacy\":true,\"calls\":{calls},\"payload\":{payload}}}"
                ))
            }
            // An import the plugin was not granted: the broker still gates it.
            "legacy.denied" => Ok(match host::entity_get("content", "x") {
                Ok(_) => "\"allowed\"".to_owned(),
                Err(error) => format!("\"{}\"", error.code),
            }),
            "legacy.fail" => Err(error("plugin", "legacy failure on purpose")),
            // Every import of the 0.1 interface, reporting `ok` or the error code of each.
            "legacy.all" => {
                fn code<T>(result: Result<T, PluginError>) -> String {
                    match result {
                        Ok(_) => "ok".to_owned(),
                        Err(error) => error.code,
                    }
                }
                let request = corlith::plugin::types::HttpRequest {
                    method: "GET".to_owned(),
                    url: "https://api.example.com/ok".to_owned(),
                    headers: Vec::new(),
                    body: Vec::new(),
                };
                let outcomes = [
                    ("log", code(host::log(LogLevel::Warn, "all"))),
                    ("kv_set", code(host::kv_set("k", "v"))),
                    ("kv_get", code(host::kv_get("k"))),
                    ("kv_list", code(host::kv_list(""))),
                    ("kv_delete", code(host::kv_delete("k"))),
                    ("entity_get", code(host::entity_get("content", "1"))),
                    ("entity_query", code(host::entity_query("content", "{}"))),
                    (
                        "entity_save",
                        code(host::entity_save("content", "{\"id\":\"2\"}")),
                    ),
                    ("entity_delete", code(host::entity_delete("content", "2"))),
                    ("config_get", code(host::config_get("greeting"))),
                    ("http_fetch", code(host::http_fetch(&request))),
                    ("bad_json", code(host::entity_save("content", "{"))),
                ];
                let fields: Vec<String> = outcomes
                    .iter()
                    .map(|(name, outcome)| format!("\"{name}\":\"{outcome}\""))
                    .collect();
                Ok(format!("{{{}}}", fields.join(",")))
            }
            _ => Ok(payload),
        }
    }

    fn handle_request(request: Request) -> Result<Response, PluginError> {
        if request.path == "fail" {
            return Err(error("invalid", "legacy says the input is bad"));
        }
        Ok(Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: format!("legacy {} {}", request.method, request.path).into_bytes(),
        })
    }
}

export!(Legacy);
