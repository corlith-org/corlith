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
//!
//! Built for any other target (`cargo test` on the author's machine), the same functions
//! talk to an in-memory host instead: see [`mock`].

pub mod admin;
pub mod content;
#[cfg(not(target_arch = "wasm32"))]
pub mod mock;
pub mod outside;
pub mod packages;
pub mod personal;
pub mod records;
pub mod services;
pub mod ui;
pub mod visitors;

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

use bindings::corlith::plugin::types as wit;
#[cfg(target_arch = "wasm32")]
use bindings::corlith::plugin::{
    content as raw_content, host as raw, outside as raw_outside, packages as raw_packages,
    visitors as raw_visitors,
};
#[cfg(not(target_arch = "wasm32"))]
use mock::{raw, raw_content, raw_outside, raw_packages, raw_visitors};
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
        Error, Plugin, Principal, Request, Response, Result, Value, accounts, config, connection,
        entity, events, files, http, items, jobs, json, kv, links, log, mail, media, meta, package,
        register_plugin, store, uploads, visitor,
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
    /// Something changed meanwhile, or is taken.
    pub const CONFLICT: &'static str = "conflict";
    /// A quota is used up.
    pub const LIMIT: &'static str = "limit";
    pub const TOO_LARGE: &'static str = "too_large";
    pub const UNAVAILABLE: &'static str = "unavailable";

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

    pub fn is_conflict(&self) -> bool {
        self.code == Self::CONFLICT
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

impl From<services::ServiceError> for Error {
    fn from(error: services::ServiceError) -> Self {
        Self::new(error.code, error.message)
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
    /// Where the visitor reached the route (`/plugins/<id>/`, or the path it is mounted at).
    pub mount: String,
    /// Language of the page.
    pub language: String,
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

    /// Which drawing of a form or button was sent: new each time the host draws it, the same when
    /// that drawing is sent again (a double click). It says nothing about the visitor, and they
    /// cannot choose it. `None` for a request that came from no page of the site (a webhook).
    pub fn drawn(&self) -> Option<&str> {
        self.header("corlith-drawn")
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

    /// Send the visitor to another site after a `POST`: only to a host the plugin holds
    /// `redirect:<host>` for.
    pub fn redirect(location: impl Into<String>) -> Self {
        Self {
            status: 303,
            headers: vec![("location".into(), location.into())],
            body: Vec::new(),
        }
    }

    /// A calendar the host writes as `text/calendar`.
    pub fn calendar(calendar: &services::Calendar) -> Result<Self> {
        calendar.check()?;
        Self::typed(services::CALENDAR_REPLY, calendar)
    }

    /// A feed the host writes as RSS.
    pub fn feed(feed: &services::Feed) -> Result<Self> {
        feed.check()?;
        Self::typed(services::FEED_REPLY, feed)
    }

    /// A file of the media library, sent as a download.
    pub fn file(file: &services::FileReply) -> Result<Self> {
        file.check()?;
        Self::typed(services::FILE_REPLY, file)
    }

    fn typed<T: Serialize>(content_type: &str, value: &T) -> Result<Self> {
        Ok(Self::new(200, content_type, serde_json::to_vec(value)?))
    }

    pub fn text(body: impl Into<String>) -> Self {
        Self::new(200, "text/plain; charset=utf-8", body.into())
    }

    /// Have the browser save this answer (JSON, plain text, CSV or a picture) as a file called
    /// `name`, whose ending fits the type: `export.json`. Under another ending it is not saved.
    pub fn saved_as(self, name: &str) -> Result<Self> {
        services::check_file_name(name)?;
        Ok(self.with_header(
            "content-disposition",
            format!("attachment; filename=\"{name}\""),
        ))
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

    /// Do one of the manifest's `[[actions]]`, for another package or the host: `from` says
    /// who asks. The answer has the shape the manifest declares.
    fn on_action(&self, name: &str, from: packages::CallFrom, payload: Value) -> Result<Value> {
        let _ = (from, payload);
        Err(Error::new(
            Error::NOT_FOUND,
            format!("no action is called `{name}`"),
        ))
    }

    /// Answer `filter` of the package `owner`, as `[[filter_handlers]]` declares.
    fn on_filter(&self, owner: &str, filter: &str, payload: Value) -> Result<Value> {
        let _ = payload;
        Err(Error::new(
            Error::NOT_FOUND,
            format!("`{owner}.{filter}` is not answered"),
        ))
    }

    /// Handle a job queued with [`jobs::enqueue`] or a schedule of the manifest. After an
    /// error it is tried again, so doing it twice must do no harm.
    fn on_job(&self, name: &str, payload: Value) -> Result<()> {
        let _ = payload;
        Err(Error::plugin(format!("no job is called `{name}`")))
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

            fn handle_job(
                name: ::std::string::String,
                payload: ::std::string::String,
            ) -> ::std::result::Result<(), $crate::bindings::corlith::plugin::types::PluginError>
            {
                $crate::__private::handle_job::<$plugin>(&name, &payload)
            }

            fn handle_action(
                name: ::std::string::String,
                call: ::std::string::String,
            ) -> ::std::result::Result<
                ::std::string::String,
                $crate::bindings::corlith::plugin::types::PluginError,
            > {
                $crate::__private::handle_action::<$plugin>(&name, &call)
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

    pub fn handle_job<P: Plugin>(
        name: &str,
        payload: &str,
    ) -> std::result::Result<(), wit::PluginError> {
        let payload: Value = serde_json::from_str(payload).map_err(Error::from)?;
        Ok(P::default().on_job(name, payload)?)
    }

    pub fn handle_action<P: Plugin>(
        name: &str,
        call: &str,
    ) -> std::result::Result<String, wit::PluginError> {
        let call: packages::ActionCall = serde_json::from_str(call).map_err(Error::from)?;
        let plugin = P::default();
        let answer = match call.from {
            packages::CallFrom::Filter { id } => plugin.on_filter(&id, name, call.payload)?,
            from => plugin.on_action(name, from, call.payload)?,
        };
        Ok(serde_json::to_string(&answer).map_err(Error::from)?)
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
            mount: request.mount,
            language: request.language,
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

/// Content with everything interface 0.3 can do with it: in the package's own name, or, with
/// `as_visitor`, in that of the person whose request it answers.
pub mod items {
    use super::*;
    pub use crate::content::{
        FieldCondition, FormattedValue, ItemOptions, ItemOrder, ItemPage, ItemQuery, ItemRef,
        ItemSave, Order, PageSnapshot, PreviewLink, TimeRange, Translation,
    };
    use crate::services::{MediaItem, NewMedia};

    /// `entity:read:<type>`, or `content:visible` for published content and terms as whoever
    /// asks may see them (an anonymous visitor in a job, a hook or a kept piece).
    pub fn get(entity_type: &str, id: &str, options: &ItemOptions) -> Result<Option<Value>> {
        raw_content::content_get(entity_type, id, &to_json(options)?)?
            .map(from_json)
            .transpose()
    }

    /// The item of this type at an address of the site such as `/about`, without the prefix of a
    /// language: with the rights of [`get`], and `None` also for what those do not show.
    pub fn at(entity_type: &str, path: &str, options: &ItemOptions) -> Result<Option<Value>> {
        raw_content::content_at(entity_type, path, &to_json(options)?)?
            .map(from_json)
            .transpose()
    }

    /// `entity:read:<type>`, or `content:visible` as in [`get`].
    pub fn query(entity_type: &str, query: &ItemQuery) -> Result<ItemPage> {
        from_json(raw_content::content_query(entity_type, &to_json(query)?)?)
    }

    /// `entity:write:<type>`, and `content:dates` for a date.
    pub fn save(entity_type: &str, item: &ItemSave) -> Result<Value> {
        from_json(raw_content::content_save(entity_type, &to_json(item)?)?)
    }

    /// `entity:write:<type>`.
    pub fn delete(entity_type: &str, id: &str, options: &ItemOptions) -> Result<()> {
        Ok(raw_content::content_delete(
            entity_type,
            id,
            &to_json(options)?,
        )?)
    }

    /// `entity:write:<type>`, and `translations:publish` to publish it at once.
    pub fn translate(entity_type: &str, id: &str, translation: &Translation) -> Result<Value> {
        let translation = to_json(translation)?;
        from_json(raw_content::translation_save(
            entity_type,
            id,
            &translation,
        )?)
    }

    /// `entity:write:<type>`.
    pub fn set_order(entity_type: &str, order: &Order) -> Result<()> {
        Ok(raw_content::order_set(entity_type, &to_json(order)?)?)
    }

    /// `content:preview`; `until` is `YYYY-MM-DDTHH:MM:SSZ`, at most 90 days from now.
    pub fn preview(entity_type: &str, id: &str, until: &str) -> Result<PreviewLink> {
        from_json(raw_content::preview_link(entity_type, id, until)?)
    }

    /// Whether there was such a link.
    pub fn withdraw_preview(link: &str) -> Result<bool> {
        Ok(raw_content::preview_withdraw(link)?)
    }

    /// The items the visitor of this request may view. Ask before showing anything about an
    /// item: a comment, a review, a related post.
    pub fn viewable(items: Vec<ItemRef>) -> Result<Vec<ItemRef>> {
        if items.is_empty() {
            return Ok(items);
        }
        let may: Vec<bool> = from_json(raw_content::can_view(&to_json(&items)?)?)?;
        let answered = items.into_iter().zip(may);
        Ok(answered
            .filter_map(|(item, may)| may.then_some(item))
            .collect())
    }

    /// The items `account` may view, from a job: ask before a mail tells it of one
    /// (`accounts:ask`, and `entity:read:<type>` or `content:visible` for the items). The account
    /// is one the package already knows. A deleted item is one nobody may view any more.
    pub fn viewable_by(account: &str, items: Vec<ItemRef>) -> Result<Vec<ItemRef>> {
        seen_by(account, items, false)
    }

    /// [`viewable_by`], for what is said about their latest version, published or not: a draft, a
    /// change that waits for review (`entity:read:<type>`).
    pub fn latest_viewable_by(account: &str, items: Vec<ItemRef>) -> Result<Vec<ItemRef>> {
        seen_by(account, items, true)
    }

    fn seen_by(account: &str, items: Vec<ItemRef>, latest: bool) -> Result<Vec<ItemRef>> {
        if items.is_empty() {
            return Ok(items);
        }
        let may = raw_content::account_sees(account, &to_json(&items)?, latest)?;
        let may: Vec<bool> = from_json(may)?;
        let answered = items.into_iter().zip(may);
        Ok(answered
            .filter_map(|(item, may)| may.then_some(item))
            .collect())
    }

    /// `media:write`: add a file in the name of the person whose request this is.
    pub fn save_media_as_visitor(file: &NewMedia, bytes: &[u8]) -> Result<MediaItem> {
        from_json(raw_content::visitor_media_save(&to_json(file)?, bytes)?)
    }

    /// `page:inspect`, from a job.
    pub fn page_snapshot(entity_type: &str, id: &str) -> Result<PageSnapshot> {
        from_json(raw_content::page_snapshot(entity_type, id)?)
    }
}

/// Files visitors sent with a form (`uploads`). The value of a `file` input is an upload's id;
/// one that was not sent to this package does not exist for it.
pub mod uploads {
    use super::*;
    use crate::services::{MediaItem, NewMedia};
    pub use crate::visitors::{MAX_UPLOAD_PART, Upload};

    /// The name is the visitor's: show it, never trust it.
    pub fn info(id: &str) -> Result<Upload> {
        from_json(raw_visitors::upload_info(id)?)
    }

    /// At most [`MAX_UPLOAD_PART`] bytes from `offset`; empty after the end.
    pub fn read(id: &str, offset: u64, length: u32) -> Result<Vec<u8>> {
        Ok(raw_visitors::upload_read(id, offset, length)?)
    }

    /// Otherwise it is deleted after 24 hours.
    pub fn keep(id: &str) -> Result<()> {
        Ok(raw_visitors::upload_keep(id)?)
    }

    /// Whether there was one.
    pub fn delete(id: &str) -> Result<bool> {
        Ok(raw_visitors::upload_delete(id)?)
    }

    /// Move it into the media library (`media:write`).
    pub fn promote(id: &str, file: &NewMedia) -> Result<MediaItem> {
        from_json(raw_visitors::upload_promote(id, &to_json(file)?)?)
    }
}

/// The visitor whose request this is. Outside of one (a hook, a job) every function here is
/// refused.
pub mod visitor {
    use super::*;
    pub use crate::visitors::{
        Card, CardFilter, CardPage, ClientSignals, Consent, ConsentCategory, Contact,
    };

    /// `client:signals`.
    pub fn signals() -> Result<ClientSignals> {
        from_json(raw_visitors::client_signals()?)
    }

    /// Whether their address is in the list an administrator typed into this setting (`client:signals`).
    pub fn is_listed(setting: &str) -> Result<bool> {
        Ok(raw_visitors::client_listed(setting)?)
    }

    /// `client:address`. Personal data: keep it only as long as it is needed.
    pub fn address() -> Result<String> {
        Ok(raw_visitors::client_address()?)
    }

    /// `visitor:contact`; `None` when nobody is signed in.
    pub fn contact() -> Result<Option<Contact>> {
        raw_visitors::visitor_contact()?.map(from_json).transpose()
    }

    /// The name of `account`, if the visitor of this request may see the site's accounts
    /// (`accounts:ask`).
    pub fn account_name(account: &str) -> Result<Option<String>> {
        Ok(raw_visitors::account_name(account, None)?)
    }

    /// The name of `account` for a mail to the account `reader`, from a job: `None` unless that
    /// reader may see the site's accounts (`accounts:ask`).
    pub fn account_name_for(account: &str, reader: &str) -> Result<Option<String>> {
        Ok(raw_visitors::account_name(account, Some(reader))?)
    }

    /// The id of this browser for this package, if it has one (`visitor:guest`).
    pub fn guest() -> Result<Option<String>> {
        Ok(raw_visitors::guest_id(false)?)
    }

    /// [`guest`], made if there is none. Refused while answering a `GET`.
    pub fn guest_or_new() -> Result<String> {
        raw_visitors::guest_id(true)?.ok_or_else(|| Error::new("unavailable", "no guest id"))
    }

    /// Remember that this browser took part (`visitor:returning`). Refused while answering a `GET`.
    pub fn remember(key: &str, days: u32) -> Result<()> {
        Ok(raw_visitors::remember(key, days)?)
    }

    /// `visitor:returning`.
    pub fn is_remembered(key: &str) -> Result<bool> {
        Ok(raw_visitors::remembered(key)?)
    }

    /// What they agreed to; `None` until they chose.
    pub fn consent() -> Result<Consent> {
        from_json(raw_visitors::consent_get()?)
    }

    /// Keep what they just chose (`consent`). Refused while answering a `GET`.
    pub fn set_consent(choices: &Consent) -> Result<()> {
        Ok(raw_visitors::consent_set(&to_json(choices)?)?)
    }

    /// The people this visitor may see (`cards:visible`).
    pub fn cards(filter: &CardFilter) -> Result<CardPage> {
        from_json(raw_visitors::cards_visible(&to_json(filter)?)?)
    }
}

/// Accounts of the site at other services (`connections`), which the manifest names in
/// `[[connections]]`. The host holds the tokens and adds them to each request.
pub mod connection {
    use super::*;
    pub use crate::outside::ConnectionState;

    pub fn state(name: &str) -> Result<ConnectionState> {
        from_json(raw_outside::connection_state(name)?)
    }

    /// To one of the connection's `hosts`. An `authorization` header of your own is refused.
    pub fn fetch(name: &str, request: &http::Request) -> Result<http::Response> {
        Ok(raw_outside::connection_fetch(name, request)?)
    }
}

/// What the core found out about the links in published content (`links:results`).
pub mod links {
    use super::*;
    pub use crate::outside::{FoundLink, LinkPage, LinkQuery};

    pub fn query(query: &LinkQuery) -> Result<LinkPage> {
        from_json(raw_outside::links_query(&to_json(query)?)?)
    }

    /// Ask for the links of an item to be tried again.
    pub fn recheck(entity_type: &str, id: &str) -> Result<()> {
        Ok(raw_outside::links_recheck(entity_type, id)?)
    }
}

/// Private files for one person (`files:grant`, `media:read`).
pub mod files {
    use super::*;
    pub use crate::visitors::{FileGrant, FileLink, Holder};

    pub fn grant(grant: &FileGrant) -> Result<FileLink> {
        from_json(raw_visitors::file_grant(&to_json(grant)?)?)
    }

    /// Whether there was such a grant.
    pub fn revoke(id: &str) -> Result<bool> {
        Ok(raw_visitors::file_revoke(id)?)
    }
}

/// What the events of 0.3 bring to `Plugin::on_hook`: `serde_json::from_value` of the payload
/// as a [`Batch`](events::Batch).
pub mod events {
    pub use crate::outside::{MailOutcome, MailResult};
    pub use crate::visitors::{
        AccountEvent, Batch, FileServed, Interaction, LinkFollowed, PageMeasured, PageMissing,
        PieceInteracted, SearchChosen, SearchPerformed,
    };
}

/// What every package may know of the site, and what one may be allowed to change for every
/// visitor: from an administration route that is not a `GET`, or a job.
pub mod site {
    use super::*;
    pub use crate::content::SiteInfo;
    pub use crate::visitors::{
        GateAnswer, GateException, GateRule, GateScope, GateStatus, GateStay, PatternKind,
        RedirectRule, ShortLink, SitemapPage,
    };
    pub use crate::visitors::{MAX_EXCEPTIONS, MAX_STAY_DAYS};

    /// Put `rules` in place of the package's own (`site:gate`).
    pub fn set_gate(rules: &[GateRule]) -> Result<()> {
        Ok(raw_visitors::gate_set(&to_json(&rules)?)?)
    }

    /// Put `rules` in place of those set before (`redirects:rules`).
    pub fn set_redirects(rules: &[RedirectRule]) -> Result<()> {
        Ok(raw_visitors::redirect_rules_set(&to_json(&rules)?)?)
    }

    /// `links:short`, only from an administration route.
    pub fn set_short_link(link: &ShortLink) -> Result<()> {
        Ok(raw_visitors::short_link_set(&to_json(link)?)?)
    }

    /// Whether there was one.
    pub fn remove_short_link(path: &str) -> Result<bool> {
        Ok(raw_visitors::short_link_remove(path)?)
    }

    /// `site:files`; empty text takes the file away.
    pub fn set_file(name: &str, text: &str) -> Result<()> {
        Ok(raw_visitors::site_file_set(name, text)?)
    }

    /// Put `pages` in place of the package's pages in the sitemap (`sitemap:pages`). The host
    /// leaves out what a visitor who is not signed in cannot open.
    pub fn set_sitemap(pages: &[SitemapPage]) -> Result<()> {
        Ok(raw_visitors::sitemap_set(&to_json(&pages)?)?)
    }

    pub fn info() -> Result<SiteInfo> {
        from_json(raw_content::site_info()?)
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

    /// To the host an administrator typed into this setting of type `host`
    /// (`http:fetch:configured`).
    pub fn fetch_configured(setting: &str, request: &Request) -> Result<Response> {
        Ok(raw_outside::configured_fetch(setting, request)?)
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

fn from_json<T: DeserializeOwned>(json: String) -> Result<T> {
    Ok(serde_json::from_str(&json)?)
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

/// The plugin's own records (`records` capability), in the collections its manifest
/// declares.
pub mod store {
    use super::*;
    use crate::records::{Aggregate, Group, Groups, Increment, Page, Query, Stored};
    pub use crate::records::{Change, Changed};

    /// A stored record, read as `T`.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Versioned<T> {
        pub value: T,
        /// For [`replace`].
        pub version: u64,
    }

    /// Store `value` whatever is there now; returns its version.
    pub fn put<T: Serialize + ?Sized>(collection: &str, id: &str, value: &T) -> Result<u64> {
        Ok(raw::records_put(collection, id, &to_json(value)?, None)?)
    }

    /// Store a new record; a `conflict` if there is one.
    pub fn create<T: Serialize + ?Sized>(collection: &str, id: &str, value: &T) -> Result<u64> {
        replace(collection, id, value, crate::records::ABSENT)
    }

    /// Store `value` only if the record still has version `expected`, else a `conflict`.
    pub fn replace<T: Serialize + ?Sized>(
        collection: &str,
        id: &str,
        value: &T,
        expected: u64,
    ) -> Result<u64> {
        let value = to_json(value)?;
        Ok(raw::records_put(collection, id, &value, Some(expected))?)
    }

    pub fn get<T: DeserializeOwned>(collection: &str, id: &str) -> Result<Option<Versioned<T>>> {
        let Some(json) = raw::records_get(collection, id)? else {
            return Ok(None);
        };
        let stored: Stored = from_json(json)?;
        Ok(Some(Versioned {
            value: serde_json::from_value(stored.value)?,
            version: stored.version,
        }))
    }

    /// Whether it existed.
    pub fn delete(collection: &str, id: &str) -> Result<bool> {
        Ok(raw::records_delete(collection, id, None)?)
    }

    pub fn query(collection: &str, query: &Query) -> Result<Page> {
        from_json(raw::records_query(collection, &to_json(query)?)?)
    }

    pub fn aggregate(collection: &str, aggregate: &Aggregate) -> Result<Groups> {
        from_json(raw::records_aggregate(collection, &to_json(aggregate)?)?)
    }

    /// How many records match `aggregate`'s conditions: its `count` measure over all of them.
    pub fn count(collection: &str, query: &Query) -> Result<u64> {
        let count = Aggregate {
            filter: query.filter.clone(),
            ..Aggregate::count()
        };
        let groups: Vec<Group> = aggregate(collection, &count)?.groups;
        Ok(groups
            .first()
            .and_then(|group| group.values.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or(0))
    }

    /// Make up to 50 changes, all of them or none; what each did, in the same order.
    pub fn batch(changes: &[Change]) -> Result<Vec<Changed>> {
        from_json(raw::records_batch(&to_json(changes)?)?)
    }

    /// Change one integer atomically; returns its new value. Leaving the bounds is a
    /// `conflict` and changes nothing.
    pub fn increment(collection: &str, id: &str, change: &Increment) -> Result<i64> {
        Ok(raw::records_increment(collection, id, &to_json(change)?)?)
    }
}

/// Other packages: asking them (`package:call:<id>` capability), and letting them change this
/// one's values (`[[filters]]`).
pub mod package {
    use super::*;
    pub use crate::packages::{CallFrom, FilterHandler};

    /// Ask package `id` for one of its actions.
    pub fn call<I: Serialize + ?Sized, O: DeserializeOwned>(
        id: &str,
        action: &str,
        payload: &I,
    ) -> Result<O> {
        from_json(raw_packages::package_call(id, action, &to_json(payload)?)?)
    }

    pub fn handlers(filter: &str) -> Result<Vec<FilterHandler>> {
        from_json(raw_packages::filter_handlers(filter)?)
    }

    /// Give `value` to every package that answers `filter`, in order, each seeing what the
    /// ones before it made of it. `accept` is given the value and the answer: what it returns
    /// is the next value, `None` drops the answer. So does a package that fails.
    pub fn filter<T: Serialize, O: DeserializeOwned>(
        filter: &str,
        mut value: T,
        accept: impl Fn(&T, O) -> Option<T>,
    ) -> Result<T> {
        for handler in handlers(filter)? {
            let payload = to_json(&value)?;
            let answer = raw_packages::filter_call(filter, &handler.package, &payload)
                .map_err(Error::from)
                .and_then(from_json);
            match answer {
                Ok(answer) => {
                    if let Some(next) = accept(&value, answer) {
                        value = next;
                    }
                }
                Err(error) => log::warn(format!(
                    "`{}` did not answer `{filter}`: {error}",
                    handler.package
                )),
            }
        }
        Ok(value)
    }
}

/// Mail from the site's own address (`mail:send` capability).
pub mod mail {
    use super::*;
    pub use crate::outside::{Attachment, Delivery, Recipient};

    /// A message to an address, an account or a role, with copies and files. Returns its id,
    /// which the event `mail.result` names.
    pub fn deliver(delivery: &Delivery) -> Result<String> {
        Ok(raw_outside::mail_deliver(&to_json(delivery)?)?)
    }

    /// The addresses a delivery may name as its `sender`, the site's own first. Offer them in a
    /// choice, and ask again before sending: an administrator may have taken one back.
    pub fn senders() -> Result<Vec<String>> {
        from_json(raw_outside::mail_senders()?)
    }

    pub use crate::services::{Mail, MailBlock};

    pub fn send(mail: &Mail) -> Result<String> {
        Ok(raw::mail_send(&to_json(mail)?)?)
    }
}

/// Work done later (`jobs` capability): the host calls [`Plugin::on_job`].
pub mod jobs {
    use super::*;
    pub use crate::services::JobOptions;

    pub fn enqueue<T: Serialize + ?Sized>(
        name: &str,
        payload: &T,
        options: &JobOptions,
    ) -> Result<String> {
        Ok(raw::job_enqueue(
            name,
            &to_json(payload)?,
            &to_json(options)?,
        )?)
    }

    /// Drop the waiting job with this key; whether there was one.
    pub fn cancel(key: &str) -> Result<bool> {
        Ok(raw::job_cancel(key)?)
    }
}

/// The media library (`media:read`, `media:public` for its public files only, and `media:write`).
pub mod media {
    use super::*;

    /// Fetch a picture from a host the package may fetch from into the library
    /// (`media:write`), so no visitor's browser asks the other site for it.
    pub fn import(
        url: &str,
        file: &crate::services::NewMedia,
    ) -> Result<crate::services::MediaItem> {
        from_json(raw_outside::media_import(url, &to_json(file)?)?)
    }

    /// The bytes of a picture, at most `width` (16 to 2,048) pixels wide and 1 MiB large.
    pub fn read(id: &str, width: u32) -> Result<Vec<u8>> {
        Ok(raw_outside::media_read(id, width)?)
    }

    pub use crate::services::{MediaItem, MediaKind, MediaPage, MediaPatch, MediaQuery, NewMedia};

    pub fn get(id: &str) -> Result<Option<MediaItem>> {
        raw::media_get(id)?.map(from_json).transpose()
    }

    pub fn query(query: &MediaQuery) -> Result<MediaPage> {
        from_json(raw::media_query(&to_json(query)?)?)
    }

    pub fn save(file: &NewMedia, bytes: &[u8]) -> Result<MediaItem> {
        from_json(raw::media_save(&to_json(file)?, bytes)?)
    }

    pub fn update(id: &str, patch: &MediaPatch) -> Result<MediaItem> {
        from_json(raw::media_update(id, &to_json(patch)?)?)
    }
}

/// Address, title, description and redirects of content (`content:meta` capability).
pub mod meta {
    use super::*;
    pub use crate::services::{Meta, MetaPatch};

    pub fn get(entity_type: &str, id: &str) -> Result<Option<Meta>> {
        raw::meta_get(entity_type, id)?.map(from_json).transpose()
    }

    pub fn set(entity_type: &str, id: &str, patch: &MetaPatch) -> Result<Meta> {
        from_json(raw::meta_set(entity_type, id, &to_json(patch)?)?)
    }
}

/// Signing in through another service (`accounts:sign_in`) and roles that run out
/// (`accounts:roles`).
pub mod accounts {
    use super::*;
    pub use crate::services::{AccountLink, AccountLinked};

    pub fn link(step: &AccountLink) -> Result<AccountLinked> {
        from_json(raw::account_link(&to_json(step)?)?)
    }

    /// Give `account` a role until `until` (`YYYY-MM-DDTHH:MM:SSZ`).
    pub fn grant(account: &str, role: &str, until: &str) -> Result<()> {
        Ok(raw::account_grant(account, role, until)?)
    }

    /// Whether the plugin had given it.
    pub fn revoke(account: &str, role: &str) -> Result<bool> {
        Ok(raw::account_revoke(account, role)?)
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

#[cfg(test)]
mod tests;
