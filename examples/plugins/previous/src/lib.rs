//! A plugin built directly against the frozen interface `wit/frozen/plugin@0.2.0.wit`,
//! without the SDK. The host must keep running it unchanged while that version is supported.

wit_bindgen::generate!({
    path: "../../../wit/frozen/plugin@0.2.0.wit",
    world: "plugin",
});

use corlith::plugin::host;
use corlith::plugin::types::LogLevel;

struct Previous;

impl Guest for Previous {
    fn handle_hook(hook: String, payload: String) -> Result<String, PluginError> {
        match hook.as_str() {
            "previous.echo" => {
                host::log(LogLevel::Info, "previous hook called")?;
                host::kv_set("last", &payload)?;
                let last = host::kv_get("last")?.unwrap_or_default();
                Ok(format!("{{\"previous\":true,\"payload\":{last}}}"))
            }
            // An import the plugin was not granted: the broker still gates it.
            "previous.denied" => Ok(match host::config_get("x") {
                Ok(_) => "\"allowed\"".to_owned(),
                Err(error) => format!("\"{}\"", error.code),
            }),
            "previous.fail" => Err(PluginError {
                code: "plugin".to_owned(),
                message: "previous failure on purpose".to_owned(),
            }),
            _ => Ok(payload),
        }
    }

    /// Answers with what 0.2 added to the request: the route and its parameters.
    fn handle_request(request: Request) -> Result<Response, PluginError> {
        let params: Vec<String> = request
            .params
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        Ok(Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: format!("{} {}", request.route, params.join("&")).into_bytes(),
        })
    }
}

export!(Previous);
