//! The reference Corlith plugin.
//!
//! * Filters the `page.props` hook, adding a `hello` prop with the greeting.
//! * Serves `GET /plugins/hello/` (a declarative UI page with a visit counter kept in its
//!   key/value store) and `POST /plugins/hello/greet` (the form on that page).

use corlith_plugin_sdk::prelude::*;

#[derive(Default)]
struct Hello;

const NAME_KEY: &str = "name";
const VISITS_KEY: &str = "visits";

fn name() -> Result<String> {
    Ok(kv::get(NAME_KEY)?.unwrap_or_else(|| "world".to_owned()))
}

impl Plugin for Hello {
    fn on_hook(&self, hook: &str, mut payload: Value) -> Result<Value> {
        if hook == "page.props"
            && let Some(props) = payload.as_object_mut()
        {
            props.insert("hello".into(), json!(format!("Hello, {}!", name()?)));
        }
        Ok(payload)
    }

    fn on_request(&self, request: Request) -> Result<Response> {
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "") => {
                let visits = kv::get_json::<u64>(VISITS_KEY)?.unwrap_or(0) + 1;
                kv::set_json(VISITS_KEY, &visits)?;
                log::info(format!("hello page visit {visits}"));
                Response::ui(
                    UiDocument::new("Hello")
                        .push(UiNode::heading(1, format!("Hello, {}!", name()?)))
                        .push(UiNode::key_value([("Visits", visits.to_string())]))
                        .push(UiNode::Form(Form::new("greet", "Save").field(
                            "name",
                            "Who should we greet?",
                            Input::Text {
                                value: name()?,
                                max_length: Some(64),
                            },
                        ))),
                )
            }
            ("POST", "greet") => {
                let name = request
                    .form()
                    .into_iter()
                    .find(|(key, _)| key == "name")
                    .map(|(_, value)| value.trim().to_owned())
                    .filter(|value| !value.is_empty() && value.len() <= 64)
                    .ok_or_else(|| Error::invalid("name is required (at most 64 bytes)"))?;
                kv::set(NAME_KEY, &name)?;
                Response::ui(
                    UiDocument::new("Saved")
                        .push(UiNode::notice(
                            NoticeLevel::Success,
                            format!("Now greeting {name}."),
                        ))
                        .push(UiNode::link("Back", "/plugins/hello/")),
                )
            }
            _ => Ok(Response::not_found()),
        }
    }
}

register_plugin!(Hello);
