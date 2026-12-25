//! An in-memory [`Host`] for tests (feature `testing`).
//!
//! It records every call that reaches it, so tests can prove that denied imports never do,
//! never touches the network (name resolution and HTTP answers are canned), and keys
//! every store by the plugin id the broker supplies.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use serde_json::Value;

use crate::capability::HostName;
use crate::content::{
    ItemPage, ItemQuery, ItemRef, ItemSave, Order, PageSnapshot, PreviewLink, SiteInfo, Translation,
};
use crate::host::{Host, LogLevel, OutboundRequest, OutboundResponse};
use crate::host_services::{
    AskedItem, Callee, ContentService, DataService, HostServices, MailJobsService, MediaReach,
    OutsideService, PackagesService, RecordsService, ServiceResult, VisitorsService,
};
use crate::outside::{Connection, ConnectionState, Delivery, LinkPage, LinkQuery};
use crate::packages::{ActionCall, FilterHandler};
use crate::records::{
    Aggregate, Change, Changed, Collection, Groups, Increment, Page, Query, Stored,
};
use crate::scope::{Acting, NestedCall, RequestScope};
use crate::services::{
    AccountLink, AccountLinked, JobOptions, Mail, MediaItem, MediaPage, MediaPatch, MediaQuery,
    MemoryServices, Meta, MetaPatch, NewMedia, ServiceError,
};
use crate::visitors::{
    CardFilter, CardPage, ClientSignals, Consent, ConsentCategory, Contact, FileGrant, FileLink,
    GateRule, RedirectRule, ShortLink, SitemapPage, Upload,
};

/// `examples/plugins` of this repository (the example and hostile guests).
pub fn examples_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins")
}

/// Build every example guest for `wasm32-wasip2` once per process and return the
/// directory holding `<name>.wasm`. Every test crate shares this command and target
/// directory, so the guests are compiled once per checkout.
pub fn example_guests() -> Result<&'static std::path::Path> {
    static BUILT: std::sync::OnceLock<std::result::Result<std::path::PathBuf, String>> =
        std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let dir = examples_dir();
            let target = dir.join("target");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
            let output = std::process::Command::new(cargo)
                .args(["build", "--release", "--target", "wasm32-wasip2"])
                .current_dir(&dir)
                // Never inherit the host build's target dir or flags.
                .env("CARGO_TARGET_DIR", &target)
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_ENCODED_RUSTFLAGS")
                .env_remove("CARGO_BUILD_TARGET")
                .output()
                .map_err(|error| format!("could not run cargo: {error}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let hint = if stderr.contains("target may not be installed") {
                    "the wasm32-wasip2 target is not installed; run `rustup target add wasm32-wasip2`\n"
                } else {
                    ""
                };
                return Err(format!("{hint}building the example guests failed:\n{stderr}"));
            }
            Ok(target.join("wasm32-wasip2").join("release"))
        })
        .as_deref()
        .map_err(Error::internal)
}

/// The compiled component of example guest `name` (built on first use).
pub fn example_guest(name: &str) -> Result<Vec<u8>> {
    let path = example_guests()?.join(format!("{name}.wasm"));
    std::fs::read(&path).map_err(|error| Error::internal(format!("{}: {error}", path.display())))
}

/// One call that reached the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCall {
    pub plugin: String,
    /// e.g. `kv_set`, `entity_save`, `http_fetch`.
    pub operation: String,
    /// Main argument (key, entity type, URL…).
    pub detail: String,
}

#[derive(Debug, Default)]
struct Inner {
    kv: BTreeMap<(String, String), String>,
    entities: BTreeMap<(String, String), Value>,
    config: BTreeMap<(String, String), Value>,
    dns: BTreeMap<String, Vec<IpAddr>>,
    http: BTreeMap<String, OutboundResponse>,
    calls: Vec<HostCall>,
    logs: Vec<(String, LogLevel, String)>,
    requests: Vec<OutboundRequest>,
    kv_delay: Option<Duration>,
    services: BTreeMap<String, MemoryServices>,
    packages: BTreeMap<String, Callee>,
    handlers: BTreeMap<(String, String), Vec<String>>,
    /// Answers of `<package>.<action or filter>`.
    answers: BTreeMap<String, Value>,
    nested: Vec<NestedCall>,
}

/// In-memory implementation of every host service. Clones share everything.
#[derive(Debug, Clone, Default)]
pub struct MemoryHost {
    inner: Arc<Mutex<Inner>>,
}

impl MemoryHost {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, plugin: &Identifier, operation: &str, detail: &str) {
        self.lock().calls.push(HostCall {
            plugin: plugin.to_string(),
            operation: operation.to_owned(),
            detail: detail.to_owned(),
        });
    }

    /// Every call that reached the host, in order.
    pub fn calls(&self) -> Vec<HostCall> {
        self.lock().calls.clone()
    }

    /// Calls made on behalf of `plugin`.
    pub fn calls_by(&self, plugin: &str) -> Vec<HostCall> {
        self.calls()
            .into_iter()
            .filter(|call| call.plugin == plugin)
            .collect()
    }

    pub fn logs(&self) -> Vec<(String, LogLevel, String)> {
        self.lock().logs.clone()
    }

    /// Outbound requests that reached the host.
    pub fn outbound_requests(&self) -> Vec<OutboundRequest> {
        self.lock().requests.clone()
    }

    /// Raw view of a key in `plugin`'s namespace.
    pub fn kv_value(&self, plugin: &str, key: &str) -> Option<String> {
        self.lock()
            .kv
            .get(&(plugin.to_owned(), key.to_owned()))
            .cloned()
    }

    /// Every `(namespace, key)` stored.
    pub fn kv_keys(&self) -> Vec<(String, String)> {
        self.lock().kv.keys().cloned().collect()
    }

    pub fn set_config(&self, plugin: &str, key: &str, value: Value) {
        self.lock()
            .config
            .insert((plugin.to_owned(), key.to_owned()), value);
    }

    pub fn insert_entity(&self, entity_type: &str, id: &str, entity: Value) {
        self.lock()
            .entities
            .insert((entity_type.to_owned(), id.to_owned()), entity);
    }

    /// Canned name resolution; unknown names fail to resolve.
    pub fn set_dns(&self, host: &str, addresses: &[&str]) {
        let addresses = addresses
            .iter()
            .filter_map(|address| address.parse().ok())
            .collect();
        self.lock().dns.insert(host.to_owned(), addresses);
    }

    /// Make every `kv_get` take this long (to simulate a slow backing service).
    pub fn set_kv_delay(&self, delay: Duration) {
        self.lock().kv_delay = Some(delay);
    }

    /// Look at or prepare `plugin`'s records, outbox, jobs, media, metadata and roles.
    pub fn with_services<T>(&self, plugin: &str, look: impl FnOnce(&mut MemoryServices) -> T) -> T {
        look(self.lock().services.entry(plugin.to_owned()).or_default())
    }

    /// A running package, with what it offers.
    pub fn set_package(&self, id: &str, callee: Callee) {
        self.lock().packages.insert(id.to_owned(), callee);
    }

    /// The packages that answer `filter` of `owner`.
    pub fn set_filter_handlers(&self, owner: &str, filter: &str, packages: &[&str]) {
        let packages = packages.iter().map(|id| (*id).to_owned()).collect();
        self.lock()
            .handlers
            .insert((owner.to_owned(), filter.to_owned()), packages);
    }

    /// What `package` answers when asked for `name`; without one it is `not_found`.
    pub fn set_answer(&self, package: &str, name: &str, answer: Value) {
        self.lock()
            .answers
            .insert(format!("{package}.{name}"), answer);
    }

    /// The calls that reached another package.
    pub fn nested_calls(&self) -> Vec<NestedCall> {
        self.lock().nested.clone()
    }

    fn serve<T>(
        &self,
        plugin: &Identifier,
        operation: &str,
        detail: &str,
        serve: impl FnOnce(&mut MemoryServices) -> T,
    ) -> T {
        self.record(plugin, operation, detail);
        self.with_services(plugin.as_str(), serve)
    }

    /// Canned response for an exact URL; other URLs get 404.
    pub fn set_http_response(&self, url: &str, response: OutboundResponse) {
        self.lock().http.insert(url.to_owned(), response);
    }
}

#[async_trait]
impl Host for MemoryHost {
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        self.record(plugin, "log", message);
        self.lock()
            .logs
            .push((plugin.to_string(), level, message.to_owned()));
    }

    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
        self.record(plugin, "kv_get", key);
        let delay = self.lock().kv_delay;
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        Ok(self.kv_value(plugin.as_str(), key))
    }

    async fn kv_set(&self, plugin: &Identifier, key: &str, value: &str) -> Result<()> {
        self.record(plugin, "kv_set", key);
        self.lock()
            .kv
            .insert((plugin.to_string(), key.to_owned()), value.to_owned());
        Ok(())
    }

    async fn kv_delete(&self, plugin: &Identifier, key: &str) -> Result<()> {
        self.record(plugin, "kv_delete", key);
        self.lock().kv.remove(&(plugin.to_string(), key.to_owned()));
        Ok(())
    }

    async fn kv_list(
        &self,
        plugin: &Identifier,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.record(plugin, "kv_list", prefix);
        Ok(self
            .lock()
            .kv
            .keys()
            .filter(|(namespace, key)| namespace == plugin.as_str() && key.starts_with(prefix))
            .map(|(_, key)| key.clone())
            .take(limit)
            .collect())
    }

    async fn entity_get(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<Option<Value>> {
        self.record(plugin, "entity_get", entity_type.as_str());
        Ok(self
            .lock()
            .entities
            .get(&(entity_type.to_string(), id.to_owned()))
            .cloned())
    }

    async fn entity_query(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        _query: Value,
    ) -> Result<Value> {
        self.record(plugin, "entity_query", entity_type.as_str());
        let items: Vec<Value> = self
            .lock()
            .entities
            .iter()
            .filter(|((kind, _), _)| kind == entity_type.as_str())
            .map(|(_, entity)| entity.clone())
            .collect();
        Ok(Value::Array(items))
    }

    async fn entity_save(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        entity: Value,
    ) -> Result<Value> {
        self.record(plugin, "entity_save", entity_type.as_str());
        let id = entity
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::invalid("id", "required"))?
            .to_owned();
        self.lock()
            .entities
            .insert((entity_type.to_string(), id), entity.clone());
        Ok(entity)
    }

    async fn entity_delete(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<()> {
        self.record(plugin, "entity_delete", entity_type.as_str());
        self.lock()
            .entities
            .remove(&(entity_type.to_string(), id.to_owned()));
        Ok(())
    }

    async fn config_get(&self, plugin: &Identifier, key: &str) -> Result<Option<Value>> {
        self.record(plugin, "config_get", key);
        Ok(self
            .lock()
            .config
            .get(&(plugin.to_string(), key.to_owned()))
            .cloned())
    }

    fn services(&self) -> HostServices {
        HostServices {
            records: Arc::new(self.clone()),
            mail_jobs: Arc::new(self.clone()),
            data: Arc::new(self.clone()),
            packages: Arc::new(self.clone()),
            content: Arc::new(self.clone()),
            visitors: Arc::new(self.clone()),
            outside: Arc::new(self.clone()),
        }
    }

    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        self.lock()
            .dns
            .get(host.as_str())
            .cloned()
            .ok_or_else(|| Error::not_found(format!("host {host}")))
    }

    async fn http_fetch(
        &self,
        plugin: &Identifier,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.record(plugin, "http_fetch", &request.url);
        let mut inner = self.lock();
        let response = inner.http.get(&request.url).cloned();
        inner.requests.push(request);
        Ok(response.unwrap_or(OutboundResponse {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
        }))
    }
}

#[async_trait]
impl RecordsService for MemoryHost {
    async fn put(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        id: &str,
        value: Value,
        expected: Option<u64>,
    ) -> ServiceResult<u64> {
        self.serve(plugin, "records_put", name, |memory| {
            memory.records.put(name, collection, id, value, expected)
        })
    }

    async fn get(
        &self,
        plugin: &Identifier,
        name: &str,
        id: &str,
    ) -> ServiceResult<Option<Stored>> {
        self.serve(plugin, "records_get", name, |memory| {
            memory.records.get(name, id)
        })
    }

    async fn delete(
        &self,
        plugin: &Identifier,
        name: &str,
        id: &str,
        expected: Option<u64>,
    ) -> ServiceResult<bool> {
        self.serve(plugin, "records_delete", name, |memory| {
            memory.records.delete(name, id, expected)
        })
    }

    async fn query(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        query: Query,
    ) -> ServiceResult<Page> {
        self.serve(plugin, "records_query", name, |memory| {
            memory.records.query(name, collection, &query)
        })
    }

    async fn aggregate(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        aggregate: Aggregate,
    ) -> ServiceResult<Groups> {
        self.serve(plugin, "records_aggregate", name, |memory| {
            memory.records.aggregate(name, collection, &aggregate)
        })
    }

    async fn increment(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        id: &str,
        increment: Increment,
    ) -> ServiceResult<i64> {
        self.serve(plugin, "records_increment", name, |memory| {
            memory.records.increment(name, collection, id, &increment)
        })
    }

    async fn batch(
        &self,
        plugin: &Identifier,
        declared: &BTreeMap<String, Collection>,
        changes: Vec<Change>,
    ) -> ServiceResult<Vec<Changed>> {
        self.serve(plugin, "records_batch", "", |memory| {
            memory.records.batch(declared, &changes)
        })
    }

    async fn search(
        &self,
        plugin: &Identifier,
        name: &str,
        collection: &Collection,
        query: Query,
    ) -> ServiceResult<Page> {
        self.serve(plugin, "records_search", name, |memory| {
            memory.records.query(name, collection, &query)
        })
    }
}

#[async_trait]
impl PackagesService for MemoryHost {
    async fn callee(&self, id: &Identifier) -> ServiceResult<Option<Callee>> {
        Ok(self.lock().packages.get(id.as_str()).cloned())
    }

    async fn filter_handlers(
        &self,
        owner: &Identifier,
        filter: &str,
    ) -> ServiceResult<Vec<FilterHandler>> {
        let key = (owner.to_string(), filter.to_owned());
        let packages = self.lock().handlers.get(&key).cloned().unwrap_or_default();
        Ok(packages
            .into_iter()
            .map(|package| FilterHandler { package })
            .collect())
    }

    async fn call(&self, call: NestedCall) -> ServiceResult<Value> {
        let ActionCall { from, .. } = &call.call;
        self.record(&call.callee, "action", &format!("{} {from:?}", call.name));
        let answer = format!("{}.{}", call.callee, call.name);
        let mut inner = self.lock();
        inner.nested.push(call);
        inner
            .answers
            .get(&answer)
            .cloned()
            .ok_or_else(|| ServiceError::not_found("no answer was prepared"))
    }
}

#[async_trait]
impl MailJobsService for MemoryHost {
    async fn send(&self, plugin: &Identifier, mail: Mail) -> ServiceResult<String> {
        self.serve(plugin, "mail_jobs_send", &mail.to.clone(), |memory| {
            memory.send(mail)
        })
    }

    async fn enqueue(
        &self,
        plugin: &Identifier,
        name: &str,
        payload: Value,
        options: JobOptions,
    ) -> ServiceResult<String> {
        self.serve(plugin, "mail_jobs_enqueue", name, |memory| {
            memory.enqueue(name, payload, options)
        })
    }

    async fn cancel(&self, plugin: &Identifier, key: &str) -> ServiceResult<bool> {
        self.serve(plugin, "mail_jobs_cancel", key, |memory| memory.cancel(key))
    }
}

#[async_trait]
impl DataService for MemoryHost {
    async fn media_get(
        &self,
        plugin: &Identifier,
        id: &str,
        reach: MediaReach,
    ) -> ServiceResult<Option<MediaItem>> {
        let found = self.serve(plugin, "media_get", id, |memory| memory.media(id))?;
        Ok(found.filter(|item| reach == MediaReach::Seen || !item.private))
    }

    async fn media_query(
        &self,
        plugin: &Identifier,
        query: MediaQuery,
        reach: MediaReach,
    ) -> ServiceResult<MediaPage> {
        let mut page = self.serve(plugin, "media_query", "", |memory| {
            memory.query_media(&query)
        })?;
        page.items
            .retain(|item| reach == MediaReach::Seen || !item.private);
        Ok(page)
    }

    async fn media_save(
        &self,
        plugin: &Identifier,
        file: NewMedia,
        bytes: Vec<u8>,
    ) -> ServiceResult<MediaItem> {
        self.serve(plugin, "media_save", &file.name, |memory| {
            memory.save_media(&file, bytes)
        })
    }

    async fn media_update(
        &self,
        plugin: &Identifier,
        id: &str,
        patch: MediaPatch,
        _reach: MediaReach,
    ) -> ServiceResult<MediaItem> {
        self.serve(plugin, "media_update", id, |memory| {
            memory.update_media(id, &patch)
        })
    }

    async fn meta_get(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<Option<Meta>> {
        self.serve(plugin, "meta_get", id, |memory| {
            Ok(memory.meta(entity_type.as_str(), id))
        })
    }

    async fn meta_set(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
        patch: MetaPatch,
    ) -> ServiceResult<Meta> {
        self.serve(plugin, "meta_set", id, |memory| {
            memory.set_meta(entity_type.as_str(), id, &patch)
        })
    }

    async fn account_link(
        &self,
        plugin: &Identifier,
        step: AccountLink,
    ) -> ServiceResult<AccountLinked> {
        self.serve(plugin, "account_link", "", |memory| {
            memory.link_account(&step)
        })
    }

    async fn account_grant(
        &self,
        plugin: &Identifier,
        account: &str,
        role: &str,
        until: &str,
    ) -> ServiceResult<()> {
        self.serve(plugin, "account_grant", role, |memory| {
            memory.grant_role(account, role, until)
        })
    }

    async fn account_revoke(
        &self,
        plugin: &Identifier,
        account: &str,
        role: &str,
    ) -> ServiceResult<bool> {
        self.serve(plugin, "account_revoke", role, |memory| {
            memory.revoke_role(account, role)
        })
    }
}

fn person(acting: &Acting) -> bool {
    !matches!(acting, Acting::Package)
}

/// `package`, or the account.
fn acting_as(acting: &Acting) -> String {
    match acting {
        Acting::Package => "package".to_owned(),
        Acting::Person { account, .. } => account.clone(),
        Acting::Visitor { account } => match account {
            Some(account) => format!("visitor {account}"),
            None => "visitor".to_owned(),
        },
    }
}

#[async_trait]
impl ContentService for MemoryHost {
    async fn site_info(&self, plugin: &Identifier) -> ServiceResult<SiteInfo> {
        self.serve(plugin, "content_site_info", "", |memory| {
            Ok(memory.content.site.clone())
        })
    }

    async fn get(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<Option<Value>> {
        self.serve(plugin, "content_get", &acting_as(acting), |memory| {
            let item = memory.content.get(person(acting), entity_type.as_str(), id);
            Ok(match acting {
                Acting::Visitor { .. } => item.filter(crate::content::MemoryContent::is_published),
                _ => item,
            })
        })
    }

    async fn locate(
        &self,
        plugin: &Identifier,
        _acting: &Acting,
        entity_type: &Identifier,
        path: &str,
    ) -> ServiceResult<Option<String>> {
        self.serve(plugin, "content_locate", path, |memory| {
            Ok(memory.content.at(entity_type.as_str(), path))
        })
    }

    async fn query(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        query: ItemQuery,
    ) -> ServiceResult<ItemPage> {
        self.serve(
            plugin,
            "content_query",
            &acting_as(acting),
            |memory| match acting {
                Acting::Visitor { .. } => memory.content.visible(entity_type.as_str(), query),
                _ => memory.content.query(entity_type.as_str(), &query),
            },
        )
    }

    async fn save(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        item: ItemSave,
    ) -> ServiceResult<Value> {
        self.serve(plugin, "content_save", &acting_as(acting), |memory| {
            memory.content.save(entity_type.as_str(), &item)
        })
    }

    async fn delete(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<()> {
        self.serve(plugin, "content_delete", &acting_as(acting), |memory| {
            memory
                .content
                .delete(person(acting), entity_type.as_str(), id)
        })
    }

    async fn translate(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        id: &str,
        translation: Translation,
    ) -> ServiceResult<Value> {
        self.serve(plugin, "content_translate", &acting_as(acting), |memory| {
            let item = ItemRef::new(entity_type.as_str(), id);
            memory.content.translate(item, translation)
        })
    }

    async fn set_order(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        _entity_type: &Identifier,
        order: Order,
    ) -> ServiceResult<()> {
        self.serve(plugin, "content_set_order", &acting_as(acting), |memory| {
            memory.content.set_order(&order)
        })
    }

    async fn preview_link(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
        until: &str,
    ) -> ServiceResult<PreviewLink> {
        self.serve(plugin, "content_preview_link", id, |memory| {
            let item = ItemRef::new(entity_type.as_str(), id);
            memory.content.preview(&item, until)
        })
    }

    async fn withdraw_preview(&self, plugin: &Identifier, link: &str) -> ServiceResult<bool> {
        self.serve(plugin, "content_withdraw_preview", link, |memory| {
            Ok(memory.content.withdraw_preview(link))
        })
    }

    async fn can_view(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        items: Vec<ItemRef>,
    ) -> ServiceResult<Vec<bool>> {
        self.serve(
            plugin,
            "content_can_view",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| memory.content.can_view(&items),
        )
    }

    async fn account_sees(
        &self,
        plugin: &Identifier,
        account: &str,
        items: Vec<AskedItem>,
        latest: bool,
    ) -> ServiceResult<Vec<bool>> {
        self.serve(plugin, "content_account_sees", account, |memory| {
            let sees = |asked: &AskedItem| {
                let content = &memory.content;
                content.account_sees(account, &asked.item, asked.published, latest)
            };
            Ok(items.iter().map(sees).collect())
        })
    }

    async fn save_media(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        file: NewMedia,
        bytes: Vec<u8>,
    ) -> ServiceResult<MediaItem> {
        self.serve(plugin, "content_save_media", &acting_as(acting), |memory| {
            memory.save_media(&file, bytes)
        })
    }

    async fn snapshot(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<PageSnapshot> {
        self.serve(plugin, "content_snapshot", id, |memory| {
            memory
                .content
                .snapshot(&ItemRef::new(entity_type.as_str(), id))
        })
    }
}

#[async_trait]
impl VisitorsService for MemoryHost {
    async fn upload_info(&self, plugin: &Identifier, id: &str) -> ServiceResult<Upload> {
        self.serve(plugin, "visitors_upload_info", id, |memory| {
            memory.visitors.info(id)
        })
    }

    async fn upload_read(
        &self,
        plugin: &Identifier,
        id: &str,
        offset: u64,
        length: u32,
    ) -> ServiceResult<Vec<u8>> {
        self.serve(plugin, "visitors_upload_read", id, |memory| {
            memory.visitors.read(id, offset, length)
        })
    }

    async fn upload_keep(&self, plugin: &Identifier, id: &str) -> ServiceResult<()> {
        self.serve(plugin, "visitors_upload_keep", id, |memory| {
            memory.visitors.keep(id)
        })
    }

    async fn upload_delete(&self, plugin: &Identifier, id: &str) -> ServiceResult<bool> {
        self.serve(plugin, "visitors_upload_delete", id, |memory| {
            Ok(memory.visitors.delete(id))
        })
    }

    async fn upload_promote(
        &self,
        plugin: &Identifier,
        id: &str,
        file: NewMedia,
    ) -> ServiceResult<MediaItem> {
        self.serve(plugin, "visitors_upload_promote", id, |memory| {
            let (_, bytes) = memory
                .visitors
                .uploads
                .get(id)
                .cloned()
                .ok_or_else(|| ServiceError::not_found("no such upload"))?;
            let saved = memory.save_media(&file, bytes)?;
            memory.visitors.delete(id);
            Ok(saved)
        })
    }

    async fn client_signals(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
    ) -> ServiceResult<ClientSignals> {
        self.serve(
            plugin,
            "visitors_client_signals",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| Ok(memory.visitors.signals.clone()),
        )
    }

    async fn client_listed(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        setting: &str,
    ) -> ServiceResult<bool> {
        self.serve(
            plugin,
            "visitors_client_listed",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| Ok(memory.visitors.listed.contains(setting)),
        )
    }

    async fn client_address(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
    ) -> ServiceResult<String> {
        self.serve(
            plugin,
            "visitors_client_address",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| Ok(memory.visitors.address.clone()),
        )
    }

    async fn contact(&self, plugin: &Identifier, account: &str) -> ServiceResult<Option<Contact>> {
        self.serve(plugin, "visitors_contact", "", |memory| {
            Ok(memory
                .visitors
                .contact
                .clone()
                .filter(|contact| contact.account == account))
        })
    }

    async fn account_name(
        &self,
        plugin: &Identifier,
        account: &str,
        reader: &str,
    ) -> ServiceResult<Option<String>> {
        self.serve(plugin, "visitors_account_name", reader, |memory| {
            Ok(memory.visitors.account_name(account, reader))
        })
    }

    async fn guest(
        &self,
        plugin: &Identifier,
        guest_scope: &Identifier,
        _scope: &RequestScope,
        create: bool,
    ) -> ServiceResult<Option<String>> {
        self.serve(plugin, "visitors_guest", guest_scope.as_str(), |memory| {
            Ok(memory.visitors.guest(create))
        })
    }

    async fn remember(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        key: &str,
        _days: u32,
    ) -> ServiceResult<()> {
        self.serve(
            plugin,
            "visitors_remember",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| {
                memory.visitors.remembered.insert(key.to_owned());
                Ok(())
            },
        )
    }

    async fn remembered(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        key: &str,
    ) -> ServiceResult<bool> {
        self.serve(
            plugin,
            "visitors_remembered",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| Ok(memory.visitors.remembered.contains(key)),
        )
    }

    async fn grant_file(&self, plugin: &Identifier, grant: FileGrant) -> ServiceResult<FileLink> {
        self.serve(plugin, "visitors_grant_file", "", |memory| {
            Ok(memory.visitors.grant(grant))
        })
    }

    async fn revoke_file(&self, plugin: &Identifier, id: &str) -> ServiceResult<bool> {
        self.serve(plugin, "visitors_revoke_file", id, |memory| {
            Ok(memory.visitors.grants.remove(id).is_some())
        })
    }

    async fn consent(&self, plugin: &Identifier, scope: &RequestScope) -> ServiceResult<Consent> {
        self.serve(
            plugin,
            "visitors_consent",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| Ok(memory.visitors.consent.clone()),
        )
    }

    async fn set_consent(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        choices: BTreeMap<ConsentCategory, bool>,
    ) -> ServiceResult<()> {
        self.serve(
            plugin,
            "visitors_set_consent",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| {
                memory.visitors.consent = Some(choices);
                Ok(())
            },
        )
    }

    async fn set_gate(&self, plugin: &Identifier, rules: Vec<GateRule>) -> ServiceResult<()> {
        self.serve(plugin, "visitors_set_gate", "", |memory| {
            memory.visitors.gate = rules;
            Ok(())
        })
    }

    async fn set_redirects(
        &self,
        plugin: &Identifier,
        rules: Vec<RedirectRule>,
    ) -> ServiceResult<()> {
        self.serve(plugin, "visitors_set_redirects", "", |memory| {
            memory.visitors.redirects = rules;
            Ok(())
        })
    }

    async fn set_short_link(&self, plugin: &Identifier, link: ShortLink) -> ServiceResult<()> {
        self.serve(plugin, "visitors_set_short_link", "", |memory| {
            memory.visitors.short_links.insert(link.path.clone(), link);
            Ok(())
        })
    }

    async fn remove_short_link(&self, plugin: &Identifier, path: &str) -> ServiceResult<bool> {
        self.serve(plugin, "visitors_remove_short_link", "", |memory| {
            Ok(memory.visitors.short_links.remove(path).is_some())
        })
    }

    async fn set_site_file(
        &self,
        plugin: &Identifier,
        name: &str,
        text: &str,
    ) -> ServiceResult<()> {
        self.serve(plugin, "visitors_set_site_file", "", |memory| {
            memory.visitors.set_file(name, text);
            Ok(())
        })
    }

    async fn set_sitemap(&self, plugin: &Identifier, pages: Vec<SitemapPage>) -> ServiceResult<()> {
        self.serve(plugin, "visitors_set_sitemap", "", |memory| {
            memory.visitors.sitemap = pages;
            Ok(())
        })
    }

    async fn cards(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        _filter: CardFilter,
    ) -> ServiceResult<CardPage> {
        self.serve(
            plugin,
            "visitors_cards",
            scope.account.as_deref().unwrap_or("anonymous"),
            |memory| {
                Ok(CardPage {
                    cards: memory.visitors.cards.clone(),
                    next: None,
                })
            },
        )
    }
}

#[async_trait]
impl OutsideService for MemoryHost {
    async fn deliver(&self, plugin: &Identifier, delivery: Delivery) -> ServiceResult<String> {
        self.serve(plugin, "outside_deliver", "", |memory| {
            Ok(memory.outside.deliver(delivery))
        })
    }

    async fn senders(&self, plugin: &Identifier) -> ServiceResult<Vec<String>> {
        self.serve(plugin, "outside_senders", "", |memory| {
            Ok(memory.outside.senders.clone())
        })
    }

    async fn connection_state(
        &self,
        plugin: &Identifier,
        connection: &Connection,
    ) -> ServiceResult<ConnectionState> {
        self.serve(plugin, "outside_state", &connection.name, |memory| {
            Ok(memory.outside.state(&connection.name))
        })
    }

    async fn token(&self, plugin: &Identifier, connection: &Connection) -> ServiceResult<String> {
        self.serve(plugin, "outside_token", &connection.name, |memory| {
            memory.outside.token(&connection.name)
        })
    }

    async fn picture(
        &self,
        plugin: &Identifier,
        id: &str,
        _width: u32,
        _reach: MediaReach,
    ) -> ServiceResult<Vec<u8>> {
        self.serve(plugin, "outside_picture", id, |memory| {
            memory.outside.picture(id)
        })
    }

    async fn links(&self, plugin: &Identifier, query: LinkQuery) -> ServiceResult<LinkPage> {
        self.serve(plugin, "outside_links", "", |memory| {
            Ok(memory.outside.links(&query))
        })
    }

    async fn recheck(&self, plugin: &Identifier, item: ItemRef) -> ServiceResult<()> {
        self.serve(plugin, "outside_recheck", &item.id.clone(), |memory| {
            memory.outside.rechecked.push(item);
            Ok(())
        })
    }
}
