//! Guest-side SDK for Corlith plugins.
//!
//! A plugin is a WebAssembly component built for `wasm32-wasip2`. With this crate a plugin
//! author writes ordinary Rust:
//!
//! ```ignore
//! use corlith_plugin_sdk::prelude::*;
//!
//! #[derive(Default)]
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
//!         log::info(format!("hook {hook}"));
//!         Ok(payload)
//!     }
//!
//!     fn on_request(&self, request: Request) -> Result<Response> {
//!         let visits = kv::get("visits")?.unwrap_or_default();
//!         Response::ui(UiDocument::new("Hello").push(UiNode::text(visits)))
//!     }
//! }
//!
//! register_plugin!(Hello);
//! ```
//!
//! Every host function is gated by a capability declared in `plugin.toml` and granted by
//! the site administrator. A call without the capability returns an [`Error`] with code
//! [`Error::CAPABILITY_DENIED`].

pub mod ui;

/// Raw bindings generated from `wit/plugin.wit` (shipped inside this crate: a copy of the
/// host repository's `wit/plugin.wit`, kept identical by a host test). Prefer the typed
/// wrappers in this crate.
#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit/plugin.wit",
        world: "plugin",
        pub_export_macro: true,
        export_macro_name: "__export_corlith_plugin",
        default_bindings_module: "corlith_plugin_sdk::bindings",
    });
}

use bindings::corlith::plugin::host as raw;
use bindings::corlith::plugin::types as wit;
pub use serde;
use serde::Serialize;
use serde::de::DeserializeOwned;
pub use serde_json::{self, Value, json};

pub use crate::ui::{
    Form, FormField, FormMethod, Input, KeyValue, NoticeLevel, SelectOption, UI_CONTENT_TYPE,
    UiDocument, UiNode,
};

/// Everything a typical plugin needs.
pub mod prelude {
    pub use crate::ui::{
        Form, FormMethod, Input, NoticeLevel, SelectOption, UI_CONTENT_TYPE, UiDocument, UiNode,
    };
    pub use crate::{
        Error, Plugin, Principal, Request, Response, Result, Value, config, entity, http, json, kv,
        log, register_plugin,
    };
}

/// An error crossing the plugin boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Stable machine-readable code (see the `CODE` constants).
    pub code: String,
    pub message: String,
}

/// Result alias used throughout the SDK.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub const CAPABILITY_DENIED: &'static str = "capability_denied";
    pub const INVALID: &'static str = "invalid";
    pub const NOT_FOUND: &'static str = "not_found";
    pub const PLUGIN: &'static str = "plugin";

    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// A failure of the plugin's own logic.
    pub fn plugin(message: impl Into<String>) -> Self {
        Self::new(Self::PLUGIN, message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID, message)
    }

    pub fn is_capability_denied(&self) -> bool {
        self.code == Self::CAPABILITY_DENIED
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::invalid(error.to_string())
    }
}

impl From<wit::PluginError> for Error {
    fn from(error: wit::PluginError) -> Self {
        Self::new(error.code, error.message)
    }
}

impl From<Error> for wit::PluginError {
    fn from(error: Error) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

/// Who is making a request, as far as the plugin is allowed to know.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, Serialize)]
pub struct Principal {
    /// `None` for anonymous visitors.
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl Principal {
    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

/// An inbound request to one of the plugin's routes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// Relative to the plugin mount, no leading slash.
    pub path: String,
    /// The manifest route that matched, e.g. `items/{id}`.
    pub route: String,
    /// The route's `{name}` placeholder values, in route order.
    pub params: Vec<(String, String)>,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub principal: Principal,
}

impl Request {
    /// The value of the route placeholder `{name}`, e.g. `param("id")` for `items/{id}`.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// First header named `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Deserialize a JSON body.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        Ok(serde_json::from_slice(&self.body)?)
    }

    /// Decode an `application/x-www-form-urlencoded` body (as posted by a UI form).
    pub fn form(&self) -> Vec<(String, String)> {
        parse_urlencoded(&String::from_utf8_lossy(&self.body))
    }

    /// Decode the query string.
    pub fn query_pairs(&self) -> Vec<(String, String)> {
        parse_urlencoded(&self.query)
    }
}

/// A response from a plugin route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body: body.into(),
        }
    }

    pub fn json<T: Serialize + ?Sized>(value: &T) -> Result<Self> {
        Ok(Self::new(
            200,
            "application/json",
            serde_json::to_vec(value)?,
        ))
    }

    /// A declarative UI document rendered by the admin frontend.
    pub fn ui(document: UiDocument) -> Result<Self> {
        Ok(Self::new(
            200,
            UI_CONTENT_TYPE,
            serde_json::to_vec(&document)?,
        ))
    }

    pub fn text(body: impl Into<String>) -> Self {
        Self::new(200, "text/plain; charset=utf-8", body.into())
    }

    pub fn not_found() -> Self {
        Self::text("not found").with_status(404)
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Implement this for your plugin type and register it with [`register_plugin!`].
///
/// A fresh instance (via `Default`) handles every call: nothing survives between calls
/// except what the plugin stores through [`kv`].
pub trait Plugin: Default {
    /// Handle a hook listed in the manifest. For filter hooks the returned value replaces
    /// the payload; the default leaves it unchanged.
    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
        let _ = hook;
        Ok(payload)
    }

    /// Handle a request to a route listed in the manifest.
    fn on_request(&self, request: Request) -> Result<Response> {
        let _ = request;
        Ok(Response::not_found())
    }
}

/// Export a [`Plugin`] implementation as the component's entry points.
#[macro_export]
macro_rules! register_plugin {
    ($plugin:ty) => {
        #[doc(hidden)]
        struct __CorlithPluginExport;

        impl $crate::bindings::Guest for __CorlithPluginExport {
            fn handle_hook(
                hook: ::std::string::String,
                payload: ::std::string::String,
            ) -> ::std::result::Result<
                ::std::string::String,
                $crate::bindings::corlith::plugin::types::PluginError,
            > {
                $crate::__private::handle_hook::<$plugin>(&hook, &payload)
            }

            fn handle_request(
                request: $crate::bindings::corlith::plugin::types::Request,
            ) -> ::std::result::Result<
                $crate::bindings::corlith::plugin::types::Response,
                $crate::bindings::corlith::plugin::types::PluginError,
            > {
                $crate::__private::handle_request::<$plugin>(request)
            }
        }

        $crate::bindings::__export_corlith_plugin!(
            __CorlithPluginExport with_types_in $crate::bindings
        );
    };
}

#[doc(hidden)]
pub mod __private {
    use super::*;

    pub fn handle_hook<P: Plugin>(
        hook: &str,
        payload: &str,
    ) -> std::result::Result<String, wit::PluginError> {
        let payload: Value = serde_json::from_str(payload).map_err(Error::from)?;
        let result = P::default().on_hook(hook, payload)?;
        Ok(serde_json::to_string(&result).map_err(Error::from)?)
    }

    pub fn handle_request<P: Plugin>(
        request: wit::Request,
    ) -> std::result::Result<wit::Response, wit::PluginError> {
        let principal = if request.principal.is_empty() {
            Principal::default()
        } else {
            serde_json::from_str(&request.principal).map_err(Error::from)?
        };
        let response = P::default().on_request(Request {
            method: request.method,
            path: request.path,
            route: request.route,
            params: request.params,
            query: request.query,
            headers: request.headers,
            body: request.body,
            principal,
        })?;
        Ok(wit::Response {
            status: response.status,
            headers: response.headers,
            body: response.body,
        })
    }
}

/// Logging through the host (`log` capability). Messages without the capability are
/// dropped; use [`log::try_log`] to observe the error.
pub mod log {
    use super::*;

    pub use wit::LogLevel as Level;

    pub fn try_log(level: Level, message: &str) -> Result<()> {
        Ok(raw::log(level, message)?)
    }

    pub fn trace(message: impl AsRef<str>) {
        let _ = try_log(Level::Trace, message.as_ref());
    }

    pub fn debug(message: impl AsRef<str>) {
        let _ = try_log(Level::Debug, message.as_ref());
    }

    pub fn info(message: impl AsRef<str>) {
        let _ = try_log(Level::Info, message.as_ref());
    }

    pub fn warn(message: impl AsRef<str>) {
        let _ = try_log(Level::Warn, message.as_ref());
    }

    pub fn error(message: impl AsRef<str>) {
        let _ = try_log(Level::Error, message.as_ref());
    }
}

/// The plugin's private key/value store (`kv` capability). Keys live in a namespace the
/// host derives from the plugin id; a plugin cannot name another plugin's namespace.
pub mod kv {
    use super::*;

    pub fn get(key: &str) -> Result<Option<String>> {
        Ok(raw::kv_get(key)?)
    }

    pub fn set(key: &str, value: &str) -> Result<()> {
        Ok(raw::kv_set(key, value)?)
    }

    pub fn delete(key: &str) -> Result<()> {
        Ok(raw::kv_delete(key)?)
    }

    /// Keys starting with `prefix`, sorted.
    pub fn list(prefix: &str) -> Result<Vec<String>> {
        Ok(raw::kv_list(prefix)?)
    }

    pub fn get_json<T: DeserializeOwned>(key: &str) -> Result<Option<T>> {
        get(key)?
            .map(|value| serde_json::from_str(&value).map_err(Error::from))
            .transpose()
    }

    pub fn set_json<T: Serialize + ?Sized>(key: &str, value: &T) -> Result<()> {
        set(key, &serde_json::to_string(value)?)
    }
}

/// Entities (`entity:read:<type>` / `entity:write:<type>` capabilities).
pub mod entity {
    use super::*;

    pub fn get(entity_type: &str, id: &str) -> Result<Option<Value>> {
        raw::entity_get(entity_type, id)?
            .map(|json| serde_json::from_str(&json).map_err(Error::from))
            .transpose()
    }

    pub fn query(entity_type: &str, query: &Value) -> Result<Value> {
        let result = raw::entity_query(entity_type, &query.to_string())?;
        Ok(serde_json::from_str(&result)?)
    }

    pub fn save(entity_type: &str, entity: &Value) -> Result<Value> {
        let saved = raw::entity_save(entity_type, &entity.to_string())?;
        Ok(serde_json::from_str(&saved)?)
    }

    pub fn delete(entity_type: &str, id: &str) -> Result<()> {
        Ok(raw::entity_delete(entity_type, id)?)
    }
}

/// The plugin's own configuration (`config:read` capability).
pub mod config {
    use super::*;

    pub fn get(key: &str) -> Result<Option<Value>> {
        raw::config_get(key)?
            .map(|json| serde_json::from_str(&json).map_err(Error::from))
            .transpose()
    }
}

/// Outbound HTTPS to allow-listed hosts (`http:fetch:<host>` capability).
pub mod http {
    use super::*;

    pub use wit::{HttpRequest as Request, HttpResponse as Response};

    pub fn fetch(request: &Request) -> Result<Response> {
        Ok(raw::http_fetch(request)?)
    }

    pub fn get(url: &str) -> Result<Response> {
        fetch(&Request {
            method: "GET".into(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        })
    }
}

fn parse_urlencoded(input: &str) -> Vec<(String, String)> {
    input
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
