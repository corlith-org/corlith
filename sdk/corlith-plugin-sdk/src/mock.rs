//! An in-memory host for testing a plugin with plain `cargo test`.
//!
//! On every target but WebAssembly the SDK's functions ([`crate::kv`], [`crate::store`],
//! [`crate::mail`]…) call the [`MockHost`] of the current thread, which checks what it is
//! given as the real host does:
//!
//! ```
//! use corlith_plugin_sdk::mock::MockHost;
//! use corlith_plugin_sdk::records::Collection;
//! use corlith_plugin_sdk::{json, store};
//!
//! let host = MockHost::install();
//! host.collection("orders", Collection::default());
//! store::put("orders", "1", &json!({"total": 500})).unwrap();
//! assert!(store::put("undeclared", "1", &json!({})).is_err());
//! ```
//!
//! Every capability is granted until [`MockHost::grant_only`] names the ones that are. What
//! only the real host can decide (who may read an item, whether a role is administrative,
//! what a provider says about an identity) is canned here, not checked.

use std::cell::{RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value;

use crate::packages::{ActionSpec, FilterSpec, Shape};
use crate::records::Collection;
use crate::services::{MemoryServices, ServiceError};
use crate::{Error, Plugin, Principal, Request, Response, Result, http, log};

/// Answers the plugin's outbound requests.
type Fetch = Box<dyn FnMut(&http::Request) -> Result<http::Response>>;

#[derive(Default)]
struct State {
    /// `None`: every capability is granted.
    granted: Option<BTreeSet<String>>,
    collections: BTreeMap<String, Collection>,
    services: MemoryServices,
    kv: BTreeMap<String, String>,
    config: BTreeMap<String, Value>,
    logs: Vec<(log::Level, String)>,
    fetch: Option<Fetch>,
    packages: Vec<OtherPackage>,
    /// Whose request is being answered.
    visitor: Option<Visitor>,
}

#[derive(Clone)]
struct Visitor {
    account: Option<String>,
    changes: bool,
}

/// Another package's answers, by action or filter.
struct OtherPackage {
    id: String,
    /// The filter it answers, or the action it does.
    name: String,
    is_filter: bool,
    input: Shape,
    output: Shape,
    answer: Answer,
}

type Answer = Rc<dyn Fn(Value) -> Result<Value>>;

thread_local! {
    static CURRENT: RefCell<Rc<RefCell<State>>> = RefCell::default();
}

fn current() -> Rc<RefCell<State>> {
    CURRENT.with(|current| current.borrow().clone())
}

/// The host the current thread's SDK calls go to.
#[derive(Clone)]
pub struct MockHost {
    state: Rc<RefCell<State>>,
}

impl std::fmt::Debug for MockHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockHost").finish_non_exhaustive()
    }
}

impl MockHost {
    /// A new, empty host, in place of the current thread's.
    pub fn install() -> Self {
        let state = Rc::new(RefCell::new(State::default()));
        CURRENT.with(|current| *current.borrow_mut() = state.clone());
        Self { state }
    }

    /// Grant these capabilities (`kv`, `mail:send`, `entity:read:content`…) and no other.
    pub fn grant_only(&self, capabilities: &[&str]) -> &Self {
        self.state.borrow_mut().granted = Some(
            capabilities
                .iter()
                .map(|capability| (*capability).to_owned())
                .collect(),
        );
        self
    }

    /// Declare a `[records.<name>]` collection.
    pub fn collection(&self, name: &str, collection: Collection) -> &Self {
        self.state
            .borrow_mut()
            .collections
            .insert(name.to_owned(), collection);
        self
    }

    pub fn config(&self, key: &str, value: impl Into<Value>) -> &Self {
        self.state
            .borrow_mut()
            .config
            .insert(key.to_owned(), value.into());
        self
    }

    pub fn entity(&self, entity_type: &str, id: &str, entity: Value) -> &Self {
        self.state
            .borrow_mut()
            .services
            .content
            .items
            .insert((entity_type.to_owned(), id.to_owned()), entity);
        self
    }

    /// Answer outbound requests with `fetch`; without one they are `unavailable`.
    pub fn on_fetch(
        &self,
        fetch: impl FnMut(&http::Request) -> Result<http::Response> + 'static,
    ) -> &Self {
        self.state.borrow_mut().fetch = Some(Box::new(fetch));
        self
    }

    /// Another package doing `action` when asked. Its payloads and answers are held to the
    /// shapes the action declares, as on a site.
    pub fn package(
        &self,
        id: &str,
        action: ActionSpec,
        answer: impl Fn(Value) -> Result<Value> + 'static,
    ) -> &Self {
        self.state.borrow_mut().packages.push(OtherPackage {
            id: id.to_owned(),
            name: action.name,
            is_filter: false,
            input: action.input,
            output: action.output,
            answer: Rc::new(answer),
        });
        self
    }

    /// Another package answering `filter` of the plugin under test, after those before it.
    pub fn filter_handler(
        &self,
        id: &str,
        filter: FilterSpec,
        answer: impl Fn(Value) -> Result<Value> + 'static,
    ) -> &Self {
        self.state.borrow_mut().packages.push(OtherPackage {
            id: id.to_owned(),
            name: filter.name,
            is_filter: true,
            input: filter.input,
            output: filter.output,
            answer: Rc::new(answer),
        });
        self
    }

    /// Records, outbox, jobs, media, metadata and roles, to look at and to prepare. Drop it
    /// before the plugin runs.
    pub fn services(&self) -> RefMut<'_, MemoryServices> {
        RefMut::map(self.state.borrow_mut(), |state| &mut state.services)
    }

    pub fn logs(&self) -> Vec<(log::Level, String)> {
        self.state.borrow().logs.clone()
    }

    /// Run the jobs that are waiting (whatever their delay), and those they queue, up to
    /// `most`; stops at the first error, leaving that job in the queue.
    pub fn run_jobs<P: Plugin>(&self, most: usize) -> Result<usize> {
        for done in 0..most {
            let Some(job) = self.services().jobs.first().cloned() else {
                return Ok(done);
            };
            P::default().on_job(&job.name, job.payload)?;
            self.services().jobs.retain(|waiting| waiting.id != job.id);
        }
        Ok(most)
    }
}

/// Builds a [`Request`] for a test.
#[derive(Debug, Clone)]
pub struct TestRequest(Request);

impl TestRequest {
    /// `route` is the manifest's path; `params` fill its placeholders.
    pub fn new(method: &str, route: &str, params: &[(&str, &str)]) -> Self {
        let mut path = route.to_owned();
        for (name, value) in params {
            path = path.replace(&format!("{{{name}}}"), value);
        }
        Self(Request {
            method: method.to_owned(),
            path,
            route: route.to_owned(),
            params: params
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            query: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
            principal: Principal::default(),
            mount: "/plugins/test/".to_owned(),
            language: "en".to_owned(),
        })
    }

    pub fn query(mut self, query: &str) -> Self {
        self.0.query = query.to_owned();
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.0.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.0.body = body.into();
        self
    }

    /// Sent with the drawing `drawn` of a form or button ([`Request::drawn`]).
    pub fn drawn(self, drawn: &str) -> Self {
        self.header("corlith-drawn", drawn)
    }

    /// A signed-in person with these permissions.
    pub fn signed_in(mut self, user_id: &str, permissions: &[&str]) -> Self {
        self.0.principal = Principal {
            user_id: Some(user_id.to_owned()),
            permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
        };
        self
    }

    pub fn send<P: Plugin>(self) -> Result<Response> {
        let visitor = Visitor {
            account: self.0.principal.user_id.clone(),
            changes: self.0.method != "GET",
        };
        let host = current();
        host.borrow_mut().visitor = Some(visitor);
        let response = P::default().on_request(self.0);
        host.borrow_mut().visitor = None;
        response
    }
}

/// The host functions of `wit/plugin.wit`, with the signatures the generated bindings have.
pub(crate) mod raw {
    use serde::de::DeserializeOwned;

    use super::raw_content::library;
    use super::{Error, ServiceError, State, Value, current};
    use crate::bindings::corlith::plugin::types::{
        HttpRequest, HttpResponse, LogLevel, PluginError,
    };
    use crate::records::Collection;

    pub(super) type Reply<T> = std::result::Result<T, PluginError>;

    pub(super) fn refuse(error: impl Into<Error>) -> PluginError {
        error.into().into()
    }

    /// Run `operation` if `capability` is granted (empty: it needs none).
    pub(super) fn with<T>(
        capability: &str,
        operation: impl FnOnce(&mut State) -> Result<T, ServiceError>,
    ) -> Reply<T> {
        let state = current();
        let mut state = state.borrow_mut();
        if state
            .granted
            .as_ref()
            .is_some_and(|granted| !capability.is_empty() && !granted.contains(capability))
        {
            return Err(refuse(ServiceError::denied(format!(
                "requires the `{capability}` capability"
            ))));
        }
        operation(&mut state).map_err(refuse)
    }

    fn records<T>(
        name: &str,
        operation: impl FnOnce(&mut State, &Collection) -> Result<T, ServiceError>,
    ) -> Reply<T> {
        with("records", |state| {
            let collection = state
                .collections
                .get(name)
                .cloned()
                .ok_or_else(|| ServiceError::invalid(format!("`{name}` is not declared")))?;
            operation(state, &collection)
        })
    }

    pub(super) fn read<T: DeserializeOwned>(json: &str) -> Result<T, ServiceError> {
        serde_json::from_str(json).map_err(|error| ServiceError::invalid(error.to_string()))
    }

    pub(super) fn write<T: serde::Serialize>(value: &T) -> Result<String, ServiceError> {
        serde_json::to_string(value).map_err(|error| ServiceError::invalid(error.to_string()))
    }

    pub fn log(level: LogLevel, message: &str) -> Reply<()> {
        with("log", |state| {
            state.logs.push((level, message.to_owned()));
            Ok(())
        })
    }

    pub fn kv_get(key: &str) -> Reply<Option<String>> {
        with("kv", |state| Ok(state.kv.get(key).cloned()))
    }

    pub fn kv_set(key: &str, value: &str) -> Reply<()> {
        with("kv", |state| {
            state.kv.insert(key.to_owned(), value.to_owned());
            Ok(())
        })
    }

    pub fn kv_delete(key: &str) -> Reply<()> {
        with("kv", |state| {
            state.kv.remove(key);
            Ok(())
        })
    }

    pub fn kv_list(prefix: &str) -> Reply<Vec<String>> {
        with("kv", |state| {
            Ok(state
                .kv
                .keys()
                .filter(|key| key.starts_with(prefix))
                .cloned()
                .collect())
        })
    }

    pub fn entity_get(entity_type: &str, id: &str) -> Reply<Option<String>> {
        with(&format!("entity:read:{entity_type}"), |state| {
            Ok(state
                .services
                .content
                .items
                .get(&(entity_type.to_owned(), id.to_owned()))
                .map(Value::to_string))
        })
    }

    /// Every item of the type, whatever the query.
    pub fn entity_query(entity_type: &str, query: &str) -> Reply<String> {
        with(&format!("entity:read:{entity_type}"), |state| {
            read::<Value>(query)?;
            let items: Vec<&Value> = state
                .services
                .content
                .items
                .iter()
                .filter(|((kind, _), _)| kind == entity_type)
                .map(|(_, entity)| entity)
                .collect();
            write(&items)
        })
    }

    pub fn entity_save(entity_type: &str, entity: &str) -> Reply<String> {
        with(&format!("entity:write:{entity_type}"), |state| {
            let entity: Value = read(entity)?;
            let id = entity
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| ServiceError::invalid("`id` is required"))?
                .to_owned();
            let json = entity.to_string();
            state
                .services
                .content
                .items
                .insert((entity_type.to_owned(), id), entity);
            Ok(json)
        })
    }

    pub fn entity_delete(entity_type: &str, id: &str) -> Reply<()> {
        with(&format!("entity:write:{entity_type}"), |state| {
            state
                .services
                .content
                .items
                .remove(&(entity_type.to_owned(), id.to_owned()));
            Ok(())
        })
    }

    pub fn config_get(key: &str) -> Reply<Option<String>> {
        with("config:read", |state| {
            Ok(state.config.get(key).map(Value::to_string))
        })
    }

    pub fn http_fetch(request: &HttpRequest) -> Reply<HttpResponse> {
        let host = request
            .url
            .strip_prefix("https://")
            .and_then(|rest| rest.split(['/', '?']).next())
            .unwrap_or_default();
        answer(&format!("http:fetch:{host}"), request)
    }

    /// What the test prepared for `request`, behind `capability`.
    pub fn answer(capability: &str, request: &HttpRequest) -> Reply<HttpResponse> {
        let fetch = with(capability, |state| {
            state
                .fetch
                .take()
                .ok_or_else(|| ServiceError::unavailable("no answer was prepared"))
        });
        // Not borrowed while it runs, so it may look at the host.
        let mut fetch = fetch?;
        let answer = fetch(request).map_err(PluginError::from);
        current().borrow_mut().fetch.get_or_insert(fetch);
        answer
    }

    pub fn records_put(
        collection: &str,
        id: &str,
        value: &str,
        expected: Option<u64>,
    ) -> Reply<u64> {
        records(collection, |state, declared| {
            let value = read(value)?;
            state
                .services
                .records
                .put(collection, declared, id, value, expected)
        })
    }

    pub fn records_get(collection: &str, id: &str) -> Reply<Option<String>> {
        records(collection, |state, _| {
            let stored = state.services.records.get(collection, id)?;
            stored.as_ref().map(write).transpose()
        })
    }

    pub fn records_delete(collection: &str, id: &str, expected: Option<u64>) -> Reply<bool> {
        records(collection, |state, _| {
            state.services.records.delete(collection, id, expected)
        })
    }

    pub fn records_query(collection: &str, query: &str) -> Reply<String> {
        records(collection, |state, declared| {
            let query = read(query)?;
            write(&state.services.records.query(collection, declared, &query)?)
        })
    }

    pub fn records_aggregate(collection: &str, aggregate: &str) -> Reply<String> {
        records(collection, |state, declared| {
            let aggregate = read(aggregate)?;
            write(
                &state
                    .services
                    .records
                    .aggregate(collection, declared, &aggregate)?,
            )
        })
    }

    pub fn records_increment(collection: &str, id: &str, change: &str) -> Reply<i64> {
        records(collection, |state, declared| {
            let change = read(change)?;
            state
                .services
                .records
                .increment(collection, declared, id, &change)
        })
    }

    pub fn records_batch(changes: &str) -> Reply<String> {
        with("records", |state| {
            let declared = &state.collections;
            write(
                &state
                    .services
                    .records
                    .batch(declared, &read::<Vec<_>>(changes)?)?,
            )
        })
    }

    pub fn mail_send(mail: &str) -> Reply<String> {
        with("mail:send", |state| state.services.send(read(mail)?))
    }

    pub fn job_enqueue(name: &str, payload: &str, options: &str) -> Reply<String> {
        with("jobs", |state| {
            state.services.enqueue(name, read(payload)?, read(options)?)
        })
    }

    pub fn job_cancel(key: &str) -> Reply<bool> {
        with("jobs", |state| state.services.cancel(key))
    }

    pub fn media_get(id: &str) -> Reply<Option<String>> {
        with("", |state| {
            let public = library(state)?;
            let found = state.services.media(id)?;
            let seen = found.filter(|item| !(public && item.private));
            seen.as_ref().map(write).transpose()
        })
    }

    pub fn media_query(query: &str) -> Reply<String> {
        with("", |state| {
            let public = library(state)?;
            let mut page = state.services.query_media(&read(query)?)?;
            page.items.retain(|item| !(public && item.private));
            write(&page)
        })
    }

    pub fn media_save(file: &str, bytes: &[u8]) -> Reply<String> {
        with("media:write", |state| {
            write(&state.services.save_media(&read(file)?, bytes.to_vec())?)
        })
    }

    pub fn media_update(id: &str, patch: &str) -> Reply<String> {
        with("media:write", |state| {
            write(&state.services.update_media(id, &read(patch)?)?)
        })
    }

    pub fn meta_get(entity_type: &str, id: &str) -> Reply<Option<String>> {
        with("content:meta", |state| {
            let meta = state.services.meta(entity_type, id);
            meta.as_ref().map(write).transpose()
        })
    }

    pub fn meta_set(entity_type: &str, id: &str, patch: &str) -> Reply<String> {
        with("content:meta", |state| {
            write(&state.services.set_meta(entity_type, id, &read(patch)?)?)
        })
    }

    pub fn account_link(step: &str) -> Reply<String> {
        with("accounts:sign_in", |state| {
            write(&state.services.link_account(&read(step)?)?)
        })
    }

    pub fn account_grant(account: &str, role: &str, until: &str) -> Reply<()> {
        with("accounts:roles", |state| {
            state.services.grant_role(account, role, until)
        })
    }

    pub fn account_revoke(account: &str, role: &str) -> Reply<bool> {
        with("accounts:roles", |state| {
            state.services.revoke_role(account, role)
        })
    }
}

/// The functions of the interface `content`.
pub(crate) mod raw_content {
    use super::raw::{Reply, read, with, write};
    use super::{State, Visitor};
    use crate::content::{
        ItemOptions, ItemQuery, ItemRef, ItemSave, MAX_PREVIEW_DAYS, MemoryContent, Order,
        Translation, check_items, check_until,
    };
    use crate::services::{ServiceError, check_key};

    type Checked<T = ()> = Result<T, ServiceError>;

    /// The visitor, if this answers one.
    pub(super) fn visitor(state: &State, change: bool) -> Checked<Visitor> {
        let visitor = state.visitor.clone();
        visitor
            .filter(|visitor| visitor.changes || !change)
            .ok_or_else(|| ServiceError::denied("only while answering such a request"))
    }

    fn person(state: &State, as_visitor: bool, change: bool) -> Checked {
        if as_visitor && visitor(state, change)?.account.is_none() {
            return Err(ServiceError::denied("nobody is signed in"));
        }
        Ok(())
    }

    pub(super) fn granted(state: &State, capability: &str) -> Checked {
        match &state.granted {
            Some(granted) if !granted.contains(capability) => Err(ServiceError::denied(format!(
                "requires the `{capability}` capability"
            ))),
            _ => Ok(()),
        }
    }

    /// Whether only the public files of the library are seen (`media:public` without
    /// `media:read`).
    pub(super) fn library(state: &State) -> Result<bool, ServiceError> {
        let public = !holds(state, "media:read") && holds(state, "media:public");
        if !public {
            granted(state, "media:read")?;
        }
        Ok(public)
    }

    pub fn site_info() -> Reply<String> {
        with("", |state| write(&state.services.content.site))
    }

    fn holds(state: &State, capability: &str) -> bool {
        let granted = state.granted.as_ref();
        granted.is_some_and(|granted| granted.contains(capability))
    }

    /// Whether items are read as the visitor sees them, by `content:visible`.
    fn visible(state: &State, entity_type: &str, as_visitor: bool) -> Checked<bool> {
        let everything = format!("entity:read:{entity_type}");
        let visible = matches!(entity_type, "content" | "term") && holds(state, "content:visible");
        if visible && (as_visitor || !holds(state, &everything)) {
            return Ok(true);
        }
        granted(state, &everything)?;
        Ok(false)
    }

    pub fn content_get(entity_type: &str, id: &str, options: &str) -> Reply<Option<String>> {
        with("", |state| {
            let options: ItemOptions = read(options)?;
            if visible(state, entity_type, options.as_visitor)? {
                let item = state.services.content.get(true, entity_type, id);
                let item = item.filter(MemoryContent::is_published);
                return item.as_ref().map(write).transpose();
            }
            person(state, options.as_visitor, false)?;
            let content = &state.services.content;
            let item = content.get(options.as_visitor, entity_type, id);
            item.as_ref().map(write).transpose()
        })
    }

    pub fn content_at(entity_type: &str, path: &str, options: &str) -> Reply<Option<String>> {
        let id = with("", |state| {
            visible(state, entity_type, read::<ItemOptions>(options)?.as_visitor)?;
            crate::content::check_item_path(path)?;
            Ok(state.services.content.at(entity_type, path))
        })?;
        id.map_or(Ok(None), |id| content_get(entity_type, &id, options))
    }

    pub fn content_query(entity_type: &str, query: &str) -> Reply<String> {
        with("", |state| {
            let query: ItemQuery = read(query)?;
            if visible(state, entity_type, query.as_visitor)? {
                return write(&state.services.content.visible(entity_type, query)?);
            }
            person(state, query.as_visitor, false)?;
            write(&state.services.content.query(entity_type, &query)?)
        })
    }

    pub fn content_save(entity_type: &str, item: &str) -> Reply<String> {
        with(&format!("entity:write:{entity_type}"), |state| {
            let item: ItemSave = read(item)?;
            person(state, item.as_visitor, true)?;
            if item.sets_dates() {
                granted(state, "content:dates")?;
            }
            write(&state.services.content.save(entity_type, &item)?)
        })
    }

    pub fn content_delete(entity_type: &str, id: &str, options: &str) -> Reply<()> {
        with(&format!("entity:write:{entity_type}"), |state| {
            let options: ItemOptions = read(options)?;
            person(state, options.as_visitor, true)?;
            let content = &mut state.services.content;
            content.delete(options.as_visitor, entity_type, id)
        })
    }

    pub fn translation_save(entity_type: &str, id: &str, translation: &str) -> Reply<String> {
        with(&format!("entity:write:{entity_type}"), |state| {
            let translation: Translation = read(translation)?;
            person(state, translation.as_visitor, true)?;
            if translation.publish {
                granted(state, "translations:publish")?;
            }
            let item = ItemRef::new(entity_type, id);
            write(&state.services.content.translate(item, translation)?)
        })
    }

    pub fn order_set(entity_type: &str, order: &str) -> Reply<()> {
        with(&format!("entity:write:{entity_type}"), |state| {
            let order: Order = read(order)?;
            person(state, order.as_visitor, true)?;
            state.services.content.set_order(&order)
        })
    }

    pub(super) fn now() -> i64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.map_or(0, |since| since.as_secs() as i64)
    }

    pub fn preview_link(entity_type: &str, id: &str, until: &str) -> Reply<String> {
        with("content:preview", |state| {
            check_until("the end", until, now(), MAX_PREVIEW_DAYS)?;
            let item = ItemRef::new(entity_type, id);
            item.check()?;
            write(&state.services.content.preview(&item, until)?)
        })
    }

    pub fn preview_withdraw(id: &str) -> Reply<bool> {
        with("content:preview", |state| {
            check_key("the link's id", id)?;
            Ok(state.services.content.withdraw_preview(id))
        })
    }

    pub fn can_view(items: &str) -> Reply<String> {
        with("", |state| {
            visitor(state, false)?;
            write(&state.services.content.can_view(&read::<Vec<_>>(items)?)?)
        })
    }

    pub fn account_sees(account: &str, items: &str, latest: bool) -> Reply<String> {
        with("accounts:ask", |state| {
            if state.visitor.is_some() {
                return Err(ServiceError::denied("only from a job"));
            }
            check_key("the account", account)?;
            let items: Vec<ItemRef> = read(items)?;
            check_items(&items)?;
            let mut may = Vec::new();
            for item in &items {
                let published = !latest && visible(state, &item.entity_type, false)?;
                granted(state, &format!("entity:read:{}", item.entity_type))
                    .or_else(|refused| if published { Ok(()) } else { Err(refused) })?;
                let content = &state.services.content;
                may.push(content.account_sees(account, item, published, latest));
            }
            write(&may)
        })
    }

    pub fn visitor_media_save(file: &str, bytes: &[u8]) -> Reply<String> {
        with("media:write", |state| {
            person(state, true, true)?;
            write(&state.services.save_media(&read(file)?, bytes.to_vec())?)
        })
    }

    /// Whether a job asks is not simulated.
    pub fn page_snapshot(entity_type: &str, id: &str) -> Reply<String> {
        with("page:inspect", |state| {
            let item = ItemRef::new(entity_type, id);
            write(&state.services.content.snapshot(&item)?)
        })
    }
}

/// The functions of the interface `visitors`.
pub(crate) mod raw_visitors {
    use super::State;
    use super::raw::{Reply, read, with, write};
    use super::raw_content::{granted, now, visitor};
    use crate::services::{ServiceError, check_key};
    use crate::visitors::{
        CardFilter, CardPage, Consent, FileGrant, GateRule, RedirectRule, ShortLink, SitemapPage,
        check_gate, check_redirects, check_remember, check_short_path, check_site_file,
        check_sitemap,
    };

    /// What changes the site for everyone is refused to a visitor's `GET`. Whether a route is
    /// one of the administration is not simulated.
    fn administering(state: &State) -> Result<(), ServiceError> {
        match &state.visitor {
            Some(visitor) if !visitor.changes => Err(ServiceError::denied("not from a GET")),
            _ => Ok(()),
        }
    }

    pub fn upload_info(id: &str) -> Reply<String> {
        with("uploads", |state| write(&state.services.visitors.info(id)?))
    }

    pub fn upload_read(id: &str, offset: u64, length: u32) -> Reply<Vec<u8>> {
        with("uploads", |state| {
            state.services.visitors.read(id, offset, length)
        })
    }

    pub fn upload_keep(id: &str) -> Reply<()> {
        with("uploads", |state| state.services.visitors.keep(id))
    }

    pub fn upload_delete(id: &str) -> Reply<bool> {
        with("uploads", |state| Ok(state.services.visitors.delete(id)))
    }

    pub fn upload_promote(id: &str, file: &str) -> Reply<String> {
        with("uploads", |state| {
            granted(state, "media:write")?;
            let (_, bytes) = state
                .services
                .visitors
                .uploads
                .get(id)
                .cloned()
                .ok_or_else(|| ServiceError::not_found("no such upload"))?;
            let saved = state.services.save_media(&read(file)?, bytes)?;
            state.services.visitors.delete(id);
            write(&saved)
        })
    }

    pub fn client_signals() -> Reply<String> {
        with("client:signals", |state| {
            visitor(state, false)?;
            write(&state.services.visitors.signals)
        })
    }

    pub fn client_listed(setting: &str) -> Reply<bool> {
        with("client:signals", |state| {
            visitor(state, false)?;
            Ok(state.services.visitors.listed.contains(setting))
        })
    }

    pub fn client_address() -> Reply<String> {
        with("client:address", |state| {
            visitor(state, false)?;
            Ok(state.services.visitors.address.clone())
        })
    }

    pub fn visitor_contact() -> Reply<Option<String>> {
        with("visitor:contact", |state| {
            let account = visitor(state, false)?.account;
            let contact = state.services.visitors.contact.as_ref();
            let own = contact.filter(|contact| Some(&contact.account) == account.as_ref());
            own.map(write).transpose()
        })
    }

    pub fn account_name(account: &str, reader: Option<&str>) -> Reply<Option<String>> {
        with("accounts:ask", |state| {
            check_key("the account", account)?;
            let reader = match (&state.visitor, reader) {
                (Some(visitor), None) => visitor.account.clone(),
                (None, Some(reader)) => Some(reader.to_owned()),
                _ => {
                    return Err(ServiceError::denied(
                        "for a visitor, or in a job for a reader",
                    ));
                }
            };
            let visitors = &state.services.visitors;
            Ok(reader.and_then(|reader| visitors.account_name(account, &reader)))
        })
    }

    pub fn guest_id(create: bool) -> Reply<Option<String>> {
        with("visitor:guest", |state| {
            visitor(state, create)?;
            Ok(state.services.visitors.guest(create))
        })
    }

    pub fn remember(key: &str, days: u32) -> Reply<()> {
        with("visitor:returning", |state| {
            check_remember(key, days)?;
            visitor(state, true)?;
            state.services.visitors.remembered.insert(key.to_owned());
            Ok(())
        })
    }

    pub fn remembered(key: &str) -> Reply<bool> {
        with("visitor:returning", |state| {
            visitor(state, false)?;
            Ok(state.services.visitors.remembered.contains(key))
        })
    }

    pub fn file_grant(grant: &str) -> Reply<String> {
        with("files:grant", |state| {
            granted(state, "media:read")?;
            let grant: FileGrant = read(grant)?;
            grant.check(now())?;
            write(&state.services.visitors.grant(grant))
        })
    }

    pub fn file_revoke(id: &str) -> Reply<bool> {
        with("files:grant", |state| {
            check_key("the grant", id)?;
            Ok(state.services.visitors.grants.remove(id).is_some())
        })
    }

    pub fn consent_get() -> Reply<String> {
        with("", |state| {
            visitor(state, false)?;
            write(&state.services.visitors.consent)
        })
    }

    pub fn consent_set(choices: &str) -> Reply<()> {
        with("consent", |state| {
            visitor(state, true)?;
            let choices: Consent = read(choices)?;
            state.services.visitors.consent = Some(choices.unwrap_or_default());
            Ok(())
        })
    }

    pub fn gate_set(rules: &str) -> Reply<()> {
        with("site:gate", |state| {
            administering(state)?;
            let rules: Vec<GateRule> = read(rules)?;
            check_gate(&rules, "/plugins/test/")?;
            state.services.visitors.gate = rules;
            Ok(())
        })
    }

    pub fn redirect_rules_set(rules: &str) -> Reply<()> {
        with("redirects:rules", |state| {
            administering(state)?;
            let rules: Vec<RedirectRule> = read(rules)?;
            check_redirects(&rules)?;
            state.services.visitors.redirects = rules;
            Ok(())
        })
    }

    pub fn short_link_set(link: &str) -> Reply<()> {
        with("links:short", |state| {
            administering(state)?;
            let link: ShortLink = read(link)?;
            link.check()?;
            state
                .services
                .visitors
                .short_links
                .insert(link.path.clone(), link);
            Ok(())
        })
    }

    pub fn short_link_remove(path: &str) -> Reply<bool> {
        with("links:short", |state| {
            administering(state)?;
            check_short_path(path)?;
            Ok(state.services.visitors.short_links.remove(path).is_some())
        })
    }

    pub fn site_file_set(name: &str, text: &str) -> Reply<()> {
        with("site:files", |state| {
            administering(state)?;
            check_site_file(name, text)?;
            state.services.visitors.set_file(name, text);
            Ok(())
        })
    }

    pub fn sitemap_set(pages: &str) -> Reply<()> {
        with("sitemap:pages", |state| {
            administering(state)?;
            let pages: Vec<SitemapPage> = read(pages)?;
            check_sitemap(&pages)?;
            state.services.visitors.sitemap = pages;
            Ok(())
        })
    }

    pub fn cards_visible(filter: &str) -> Reply<String> {
        with("cards:visible", |state| {
            visitor(state, false)?;
            read::<CardFilter>(filter)?.check()?;
            let cards = state.services.visitors.cards.clone();
            write(&CardPage { cards, next: None })
        })
    }
}

/// The functions of the interface `outside`. Requests get what [`MockHost::on_fetch`] prepared;
/// which hosts a connection or a setting has is the manifest's, which a test does not load.
pub(crate) mod raw_outside {
    use super::raw::{Reply, answer, read, with, write};
    use super::raw_content::{granted, library};
    use crate::bindings::corlith::plugin::types::{HttpRequest, HttpResponse};
    use crate::content::ItemRef;
    use crate::outside::{Attachment, Delivery, LinkQuery, is_picture};
    use crate::services::{NewMedia, ServiceError};

    pub fn mail_deliver(delivery: &str) -> Reply<String> {
        with("mail:send", |state| {
            let delivery: Delivery = read(delivery)?;
            delivery.check()?;
            for attachment in &delivery.attachments {
                granted(
                    state,
                    match attachment {
                        Attachment::Upload { .. } => "uploads",
                        Attachment::Media { .. } => "media:read",
                    },
                )?;
            }
            let senders = &state.services.outside.senders;
            if delivery
                .sender
                .as_ref()
                .is_some_and(|sender| !senders.contains(sender))
            {
                return Err(ServiceError::invalid(
                    "the sender is not in the site's list",
                ));
            }
            Ok(state.services.outside.deliver(delivery))
        })
    }

    pub fn mail_senders() -> Reply<String> {
        with("mail:send", |state| write(&state.services.outside.senders))
    }

    pub fn connection_state(name: &str) -> Reply<String> {
        with("connections", |state| {
            write(&state.services.outside.state(name))
        })
    }

    pub fn connection_fetch(name: &str, request: &HttpRequest) -> Reply<HttpResponse> {
        with("connections", |state| {
            let own = |(name, _): &(String, String)| {
                ["authorization", "cookie"].contains(&name.to_ascii_lowercase().as_str())
            };
            if request.headers.iter().any(own) {
                return Err(ServiceError::invalid(
                    "the host adds the authorization itself",
                ));
            }
            state.services.outside.token(name).map(|_| ())
        })?;
        answer("connections", request)
    }

    pub fn configured_fetch(_setting: &str, request: &HttpRequest) -> Reply<HttpResponse> {
        answer("http:fetch:configured", request)
    }

    pub fn media_import(url: &str, file: &str) -> Reply<String> {
        let file: NewMedia = with("media:write", |_| read(file))?;
        let response = super::raw::http_fetch(&HttpRequest {
            method: "GET".to_owned(),
            url: url.to_owned(),
            headers: Vec::new(),
            body: Vec::new(),
        })?;
        with("media:write", |state| {
            if response.status != 200 {
                return Err(ServiceError::unavailable(
                    "the other site has no such picture",
                ));
            }
            if !is_picture(&response.body) {
                return Err(ServiceError::invalid("not a picture the library takes"));
            }
            write(&state.services.save_media(&file, response.body)?)
        })
    }

    pub fn media_read(id: &str, _width: u32) -> Reply<Vec<u8>> {
        with("", |state| {
            let public = library(state)?;
            if public && state.services.media(id)?.is_some_and(|item| item.private) {
                return Err(ServiceError::not_found("no such picture"));
            }
            state.services.outside.picture(id)
        })
    }

    pub fn links_query(query: &str) -> Reply<String> {
        with("links:results", |state| {
            let query: LinkQuery = read(query)?;
            query.check()?;
            write(&state.services.outside.links(&query))
        })
    }

    pub fn links_recheck(entity_type: &str, id: &str) -> Reply<()> {
        with("links:results", |state| {
            let item = ItemRef::new(entity_type, id);
            item.check()?;
            state.services.outside.rechecked.push(item);
            Ok(())
        })
    }
}

/// The functions of the interface `packages`.
pub(crate) mod raw_packages {
    use super::raw::{Reply, read, refuse, with, write};
    use super::{Error, Value, current};
    use crate::packages::FilterHandler;
    use crate::services::ServiceError;

    fn ask(id: &str, name: &str, is_filter: bool, payload: &str) -> Reply<String> {
        let payload: Value = read(payload).map_err(refuse)?;
        let found = {
            let state = current();
            let state = state.borrow();
            let mut packages = state.packages.iter();
            packages
                .find(|other| other.id == id && other.name == name && other.is_filter == is_filter)
                .map(|other| {
                    (
                        other.input.clone(),
                        other.output.clone(),
                        other.answer.clone(),
                    )
                })
        };
        let Some((input, output, answer)) = found else {
            return Err(refuse(ServiceError::unavailable("no answer was prepared")));
        };
        input.check("the payload", &payload).map_err(refuse)?;
        // Not borrowed while it runs, so it may look at the host.
        let answer = answer(payload).map_err(|error: Error| refuse(error))?;
        output
            .check("the answer", &answer)
            .map_err(|error| refuse(ServiceError::unavailable(error.message)))?;
        write(&answer).map_err(refuse)
    }

    pub fn package_call(id: &str, action: &str, payload: &str) -> Reply<String> {
        with(&format!("package:call:{id}"), |_| Ok(()))?;
        ask(id, action, false, payload)
    }

    pub fn filter_handlers(filter: &str) -> Reply<String> {
        with("", |state| {
            let handlers: Vec<FilterHandler> = state
                .packages
                .iter()
                .filter(|other| other.is_filter && other.name == filter)
                .map(|other| FilterHandler {
                    package: other.id.clone(),
                })
                .collect();
            write(&handlers)
        })
    }

    pub fn filter_call(filter: &str, id: &str, payload: &str) -> Reply<String> {
        ask(id, filter, true, payload)
    }
}
