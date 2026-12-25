//! The host services interface 0.3 added, in one trait per area so each can be implemented
//! on its own: [`RecordsService`], [`MailJobsService`] and [`DataService`], handed to the
//! broker together as [`HostServices`] ([`crate::Host::services`]).
//!
//! As for [`crate::Host`], by the time a method runs the broker has checked the capability,
//! that the plugin declared what it names (the collection, the route, the setting, the
//! role) and the value itself (`check` in [`crate::records`] and [`crate::services`]). What
//! only the implementation can know is its to check: quotas, who and what an id is, and
//! everything the method's documentation says. Every method defaults to `unavailable`.
//!
//! The message of an `unavailable` error is never shown to the plugin (it is logged), so an
//! implementation may turn any failure into one with `?` ([`corlith_core::Error`] converts).

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Identifier};
use serde_json::Value;

use crate::content::{
    ItemPage, ItemQuery, ItemRef, ItemSave, Order, PageSnapshot, PreviewLink, SiteInfo, Translation,
};
use crate::outside::{Connection, ConnectionState, Delivery, LinkPage, LinkQuery};
use crate::packages::{ActionSpec, FilterHandler};
use crate::records::{
    Aggregate, Change, Changed, Collection, Groups, Increment, Page, Query, Stored,
};
use crate::scope::{Acting, NestedCall, RequestScope};
use crate::services::{
    AccountLink, AccountLinked, JobOptions, Mail, MediaItem, MediaPage, MediaPatch, MediaQuery,
    Meta, MetaPatch, NewMedia, ServiceError,
};
use crate::visitors::{
    CardFilter, CardPage, ClientSignals, Consent, ConsentCategory, Contact, FileGrant, FileLink,
    GateRule, RedirectRule, ShortLink, SitemapPage, Upload,
};

pub type ServiceResult<T> = Result<T, ServiceError>;

impl From<Error> for ServiceError {
    fn from(error: Error) -> Self {
        let message = error.public_message().to_string();
        match error {
            Error::NotFound(_) => Self::not_found(message),
            Error::Conflict(_) => Self::conflict(message),
            Error::Validation(_) => Self::invalid(message),
            Error::AccessDenied(_) | Error::Unauthenticated => Self::denied(message),
            other => Self::unavailable(other.to_string()),
        }
    }
}

fn unavailable<T>() -> ServiceResult<T> {
    Err(ServiceError::unavailable("no such service on this host"))
}

impl From<ServiceError> for Error {
    fn from(error: ServiceError) -> Self {
        match error.code {
            crate::codes::NOT_FOUND => Self::not_found(error.message),
            crate::codes::CONFLICT => Self::conflict(error.message),
            crate::codes::CAPABILITY_DENIED => Self::access_denied(error.message),
            crate::codes::UNAVAILABLE => Self::plugin(error.message),
            _ => Self::invalid("plugin", error.message),
        }
    }
}

/// Records. [`crate::records::MemoryRecords`] is the reference behaviour. `name` is a
/// collection the plugin declared, `collection` its declaration; the namespace is always
/// `plugin`'s. An implementation enforces the plugin's quota (`limit`) and evicts the page
/// cache tag of the plugin after a write.
#[async_trait]
pub trait RecordsService: Send + Sync + 'static {
    /// Returns the new version. `expected`: the version the record must have now
    /// ([`crate::records::ABSENT`]: none), else `conflict`; a unique value another record
    /// has is a `conflict` too. Check and write are one step.
    async fn put(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _collection: &Collection,
        _id: &str,
        _value: Value,
        _expected: Option<u64>,
    ) -> ServiceResult<u64> {
        unavailable()
    }

    async fn get(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _id: &str,
    ) -> ServiceResult<Option<Stored>> {
        unavailable()
    }

    /// Whether it existed.
    async fn delete(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _id: &str,
        _expected: Option<u64>,
    ) -> ServiceResult<bool> {
        unavailable()
    }

    async fn query(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _collection: &Collection,
        _query: Query,
    ) -> ServiceResult<Page> {
        unavailable()
    }

    async fn aggregate(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _collection: &Collection,
        _aggregate: Aggregate,
    ) -> ServiceResult<Groups> {
        unavailable()
    }

    /// Returns the new value; read, check ([`Increment::apply`]) and write are one step.
    async fn increment(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _collection: &Collection,
        _id: &str,
        _increment: Increment,
    ) -> ServiceResult<i64> {
        unavailable()
    }

    /// Every change, in order, in one transaction, or none: the error is that of the first
    /// that fails ([`crate::records::MemoryRecords::batch`]). `declared` are the plugin's
    /// collections, by name; the broker has checked each change against them.
    async fn batch(
        &self,
        _plugin: &Identifier,
        _declared: &BTreeMap<String, Collection>,
        _changes: Vec<Change>,
    ) -> ServiceResult<Vec<Changed>> {
        unavailable()
    }

    /// [`query`](Self::query) with [`Query::matches`], which `query` itself never gets: a
    /// store that cannot search answers `unavailable`, never records that do not match.
    async fn search(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _collection: &Collection,
        _query: Query,
    ) -> ServiceResult<Page> {
        unavailable()
    }
}

/// What a package offers others, as its running version declares it.
#[derive(Debug, Clone, PartialEq)]
pub struct Callee {
    pub version: semver::Version,
    pub actions: Vec<ActionSpec>,
}

/// Packages asking each other for things. The broker checks the caller's capability and
/// dependency, the callee's list of callers, both shapes, the depth and that no package comes
/// twice; [`crate::PluginManager`] has what an implementation needs
/// ([`callee`](crate::PluginManager::callee),
/// [`filter_handlers`](crate::PluginManager::filter_handlers),
/// [`run_action`](crate::PluginManager::run_action)).
#[async_trait]
pub trait PackagesService: Send + Sync + 'static {
    /// What package `id` offers; `None` if it does not run.
    async fn callee(&self, _id: &Identifier) -> ServiceResult<Option<Callee>> {
        unavailable()
    }

    /// The running packages that answer `filter` of `owner`, in the order to call them.
    async fn filter_handlers(
        &self,
        _owner: &Identifier,
        _filter: &str,
    ) -> ServiceResult<Vec<FilterHandler>> {
        unavailable()
    }

    /// Call `handle-action` of the callee, with the callee's own capabilities.
    async fn call(&self, _call: NestedCall) -> ServiceResult<Value> {
        unavailable()
    }
}

/// Mail and jobs.
#[async_trait]
pub trait MailJobsService: Send + Sync + 'static {
    /// Queue `mail` durably from the site's sender; returns its id. Honours the suppression
    /// list without telling the plugin (a suppressed message counts towards the quota like any
    /// other), and the plugin's hourly quota (`limit`). A `bulk`
    /// message names an unsubscribe route the broker has checked; the host announces an
    /// address of its own that calls it.
    async fn send(&self, _plugin: &Identifier, _mail: Mail) -> ServiceResult<String> {
        unavailable()
    }

    /// Queue a call of `handle-job`; returns its id. While a job with the same key waits,
    /// its id and nothing new.
    async fn enqueue(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _payload: Value,
        _options: JobOptions,
    ) -> ServiceResult<String> {
        unavailable()
    }

    /// Drop the plugin's waiting job with `key`; whether there was one.
    async fn cancel(&self, _plugin: &Identifier, _key: &str) -> ServiceResult<bool> {
        unavailable()
    }
}

/// How much of the media library a plugin sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaReach {
    /// `media:read`: the public files, and the private ones it saved itself.
    Seen,
    /// `media:public`: the public files. Not even a private one it saved itself.
    Public,
}

/// Media, content metadata and accounts.
#[async_trait]
pub trait DataService: Send + Sync + 'static {
    async fn media_get(
        &self,
        _plugin: &Identifier,
        _id: &str,
        _reach: MediaReach,
    ) -> ServiceResult<Option<MediaItem>> {
        unavailable()
    }

    async fn media_query(
        &self,
        _plugin: &Identifier,
        _query: MediaQuery,
        _reach: MediaReach,
    ) -> ServiceResult<MediaPage> {
        unavailable()
    }

    /// Through the media library: type decided from the bytes, its limits and its private
    /// files.
    async fn media_save(
        &self,
        _plugin: &Identifier,
        _file: NewMedia,
        _bytes: Vec<u8>,
    ) -> ServiceResult<MediaItem> {
        unavailable()
    }

    async fn media_update(
        &self,
        _plugin: &Identifier,
        _id: &str,
        _patch: MediaPatch,
        _reach: MediaReach,
    ) -> ServiceResult<MediaItem> {
        unavailable()
    }

    async fn meta_get(
        &self,
        _plugin: &Identifier,
        _entity_type: &Identifier,
        _id: &str,
    ) -> ServiceResult<Option<Meta>> {
        unavailable()
    }

    /// An address or redirect that is reserved or another item's is a `conflict`.
    async fn meta_set(
        &self,
        _plugin: &Identifier,
        _entity_type: &Identifier,
        _id: &str,
        _patch: MetaPatch,
    ) -> ServiceResult<Meta> {
        unavailable()
    }

    /// OpenID Connect, done by the host: state, nonce and token never reach the plugin. A
    /// `Begin` names an issuer the plugin holds `redirect:` for, one of its secret settings
    /// and one of its public routes. The implementation binds the state to the plugin and to
    /// the visitor's browser, uses it once, and refuses an account with an administrative
    /// role and an address the provider did not verify.
    async fn account_link(
        &self,
        _plugin: &Identifier,
        _step: AccountLink,
    ) -> ServiceResult<AccountLinked> {
        unavailable()
    }

    /// `role` is one an administrator listed in the plugin's settings. The implementation
    /// refuses an administrative role whatever the setting says, and writes the audit log.
    async fn account_grant(
        &self,
        _plugin: &Identifier,
        _account: &str,
        _role: &str,
        _until: &str,
    ) -> ServiceResult<()> {
        unavailable()
    }

    /// Only a role this plugin gave; whether there was one.
    async fn account_revoke(
        &self,
        _plugin: &Identifier,
        _account: &str,
        _role: &str,
    ) -> ServiceResult<bool> {
        unavailable()
    }
}

/// An item a package asks about for an account ([`ContentService::account_sees`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedItem {
    pub item: ItemRef,
    /// The package reads only what is published of this type: of anything else it hears `false`.
    pub published: bool,
}

/// Content through interface 0.3. The broker has checked the capability on the entity type
/// (and `content:dates`, `translations:publish`), that the type is open to plugins, the value
/// itself, and, for [`Acting::Person`], that somebody signed in is asking and, for a change,
/// that the request may change something. [`Acting::Visitor`] only reads: what is published,
/// as that visitor sees it.
///
/// An implementation goes through the same access checks, stages, formats and save guard as the
/// site's own forms: for a person exactly theirs, whatever the package may do. It writes
/// formatted text in the format the administrator chose for the package (a person: the one
/// named, if they may use it, else their default), refuses one hidden in `fields`, and names
/// the package, and the person, in the revision.
#[async_trait]
pub trait ContentService: Send + Sync + 'static {
    async fn site_info(&self, _plugin: &Identifier) -> ServiceResult<SiteInfo> {
        unavailable()
    }

    async fn get(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _id: &str,
    ) -> ServiceResult<Option<Value>> {
        unavailable()
    }

    /// The id of the item of this type at an address, as a visit in the name of `acting` finds
    /// it: for a person, the address of a version they may not see leads nowhere. Whether they
    /// may see the item itself is not said: the caller asks [`Self::get`] for what may be told.
    async fn locate(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _path: &str,
    ) -> ServiceResult<Option<String>> {
        unavailable()
    }

    async fn query(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _query: ItemQuery,
    ) -> ServiceResult<ItemPage> {
        unavailable()
    }

    async fn save(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _item: ItemSave,
    ) -> ServiceResult<Value> {
        unavailable()
    }

    async fn delete(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _id: &str,
    ) -> ServiceResult<()> {
        unavailable()
    }

    async fn translate(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _id: &str,
        _translation: Translation,
    ) -> ServiceResult<Value> {
        unavailable()
    }

    /// Lists belong to the plugin: two plugins' lists of one name are two lists.
    async fn set_order(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _entity_type: &Identifier,
        _order: Order,
    ) -> ServiceResult<()> {
        unavailable()
    }

    /// The address is signed, names one item, ends at `until`, is never cached or indexed, and
    /// is recorded in the item's history.
    async fn preview_link(
        &self,
        _plugin: &Identifier,
        _entity_type: &Identifier,
        _id: &str,
        _until: &str,
    ) -> ServiceResult<PreviewLink> {
        unavailable()
    }

    /// Only a link this plugin made; whether there was one.
    async fn withdraw_preview(&self, _plugin: &Identifier, _link: &str) -> ServiceResult<bool> {
        unavailable()
    }

    /// One answer per item, in order: the core's own, for the visitor of `scope`. An item that
    /// does not exist is `false`, so nothing tells it from one that is hidden.
    async fn can_view(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
        _items: Vec<ItemRef>,
    ) -> ServiceResult<Vec<bool>> {
        unavailable()
    }

    /// One answer per item, in order: whether `account` may view it, and with `latest` its latest
    /// version. `false` for whatever is not there or hidden, and for every item when the account
    /// is blocked or gone.
    async fn account_sees(
        &self,
        _plugin: &Identifier,
        _account: &str,
        _items: Vec<AskedItem>,
        _latest: bool,
    ) -> ServiceResult<Vec<bool>> {
        unavailable()
    }

    /// [`DataService::media_save`] with the person's own rights. `acting` is always a person.
    async fn save_media(
        &self,
        _plugin: &Identifier,
        _acting: &Acting,
        _file: NewMedia,
        _bytes: Vec<u8>,
    ) -> ServiceResult<MediaItem> {
        unavailable()
    }

    /// `not_found` for an item an anonymous visitor may not view.
    async fn snapshot(
        &self,
        _plugin: &Identifier,
        _entity_type: &Identifier,
        _id: &str,
    ) -> ServiceResult<PageSnapshot> {
        unavailable()
    }
}

/// Public pages: uploads, who a visitor is as far as a plugin may know, and what closes,
/// redirects or describes the site. The broker has checked the capability, the value, that
/// there is a visitor where one is needed, that what sets a cookie follows from a request that
/// may, and that what changes the site for everyone comes from an administration route or a job.
#[async_trait]
pub trait VisitorsService: Send + Sync + 'static {
    /// Only files sent to this plugin: any other is `not_found`, whoever sent it.
    async fn upload_info(&self, _plugin: &Identifier, _id: &str) -> ServiceResult<Upload> {
        unavailable()
    }

    /// At most [`MAX_UPLOAD_PART`](crate::visitors::MAX_UPLOAD_PART) bytes.
    async fn upload_read(
        &self,
        _plugin: &Identifier,
        _id: &str,
        _offset: u64,
        _length: u32,
    ) -> ServiceResult<Vec<u8>> {
        unavailable()
    }

    async fn upload_keep(&self, _plugin: &Identifier, _id: &str) -> ServiceResult<()> {
        unavailable()
    }

    async fn upload_delete(&self, _plugin: &Identifier, _id: &str) -> ServiceResult<bool> {
        unavailable()
    }

    /// Through every check of the media library.
    async fn upload_promote(
        &self,
        _plugin: &Identifier,
        _id: &str,
        _file: NewMedia,
    ) -> ServiceResult<MediaItem> {
        unavailable()
    }

    async fn client_signals(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
    ) -> ServiceResult<ClientSignals> {
        unavailable()
    }

    /// `setting` is declared as a `list` or a `text`.
    async fn client_listed(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
        _setting: &str,
    ) -> ServiceResult<bool> {
        unavailable()
    }

    async fn client_address(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
    ) -> ServiceResult<String> {
        unavailable()
    }

    /// `account` is the person signed in.
    async fn contact(
        &self,
        _plugin: &Identifier,
        _account: &str,
    ) -> ServiceResult<Option<Contact>> {
        unavailable()
    }

    /// The name of `account`, if `reader` may see the site's accounts.
    async fn account_name(
        &self,
        _plugin: &Identifier,
        _account: &str,
        _reader: &str,
    ) -> ServiceResult<Option<String>> {
        unavailable()
    }

    /// `guest_scope`: the plugin whose guest ids this one shares, else its own. The id is
    /// unrelated to any other plugin's. `create` is only ever set on a request that may set a
    /// cookie.
    async fn guest(
        &self,
        _plugin: &Identifier,
        _guest_scope: &Identifier,
        _scope: &RequestScope,
        _create: bool,
    ) -> ServiceResult<Option<String>> {
        unavailable()
    }

    /// In a signed, first-party cookie.
    async fn remember(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
        _key: &str,
        _days: u32,
    ) -> ServiceResult<()> {
        unavailable()
    }

    async fn remembered(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
        _key: &str,
    ) -> ServiceResult<bool> {
        unavailable()
    }

    /// `forbidden` files (those of another plugin, or no private file of the library) are
    /// `not_found`. The host checks holder, end and count on every use.
    async fn grant_file(&self, _plugin: &Identifier, _grant: FileGrant) -> ServiceResult<FileLink> {
        unavailable()
    }

    async fn revoke_file(&self, _plugin: &Identifier, _id: &str) -> ServiceResult<bool> {
        unavailable()
    }

    async fn consent(&self, _plugin: &Identifier, _scope: &RequestScope) -> ServiceResult<Consent> {
        unavailable()
    }

    async fn set_consent(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
        _choices: BTreeMap<ConsentCategory, bool>,
    ) -> ServiceResult<()> {
        unavailable()
    }

    /// A rule never closes sign-in, the administration or health checks; a password is compared
    /// with the hash of its setting, tries are limited and a wrong one is never logged.
    async fn set_gate(&self, _plugin: &Identifier, _rules: Vec<GateRule>) -> ServiceResult<()> {
        unavailable()
    }

    /// Expressions run in linear time; one that does not compile is `invalid`.
    async fn set_redirects(
        &self,
        _plugin: &Identifier,
        _rules: Vec<RedirectRule>,
    ) -> ServiceResult<()> {
        unavailable()
    }

    /// `conflict` for a path that is somebody else's.
    async fn set_short_link(&self, _plugin: &Identifier, _link: ShortLink) -> ServiceResult<()> {
        unavailable()
    }

    async fn remove_short_link(&self, _plugin: &Identifier, _path: &str) -> ServiceResult<bool> {
        unavailable()
    }

    /// Shown to the administrator. `conflict` for a file another plugin writes.
    async fn set_site_file(
        &self,
        _plugin: &Identifier,
        _name: &str,
        _text: &str,
    ) -> ServiceResult<()> {
        unavailable()
    }

    /// What a visitor who is not signed in cannot open is left out of the sitemap.
    async fn set_sitemap(
        &self,
        _plugin: &Identifier,
        _pages: Vec<SitemapPage>,
    ) -> ServiceResult<()> {
        unavailable()
    }

    /// Decided for the visitor of `scope` by each person's own audience choices.
    async fn cards(
        &self,
        _plugin: &Identifier,
        _scope: &RequestScope,
        _filter: CardFilter,
    ) -> ServiceResult<CardPage> {
        unavailable()
    }
}

/// Mail and other services beyond [`MailJobsService`]. The broker has checked the capability
/// and the value; it makes the requests of a connection itself.
#[async_trait]
pub trait OutsideService: Send + Sync + 'static {
    /// Queue the message, as [`MailJobsService::send`] does, and answer an id that tells
    /// nothing of its readers. Each account of a role gets a message of its own; an unconfirmed
    /// address gets none, without the plugin learning of it. The files together have at most
    /// [`MAX_ATTACHED_BYTES`](crate::outside::MAX_ATTACHED_BYTES); an upload is this plugin's,
    /// a private media item one it saved. A `sender` an administrator did not confirm is
    /// `invalid`.
    async fn deliver(&self, _plugin: &Identifier, _delivery: Delivery) -> ServiceResult<String> {
        unavailable()
    }

    /// The addresses a message may be from, the site's own first.
    async fn senders(&self, _plugin: &Identifier) -> ServiceResult<Vec<String>> {
        unavailable()
    }

    async fn connection_state(
        &self,
        _plugin: &Identifier,
        _connection: &Connection,
    ) -> ServiceResult<ConnectionState> {
        unavailable()
    }

    /// A living access token, renewed if need be, for the broker alone: it adds it to one
    /// request and refuses an answer that repeats it. `unavailable` while nobody is signed in.
    async fn token(&self, _plugin: &Identifier, _connection: &Connection) -> ServiceResult<String> {
        unavailable()
    }

    /// The bytes of a derivative at most `width` wide. A private item this plugin did not save
    /// is `not_found`.
    async fn picture(
        &self,
        _plugin: &Identifier,
        _id: &str,
        _width: u32,
        _reach: MediaReach,
    ) -> ServiceResult<Vec<u8>> {
        unavailable()
    }

    /// Only links in content everyone may see, or of types the plugin may read.
    async fn links(&self, _plugin: &Identifier, _query: LinkQuery) -> ServiceResult<LinkPage> {
        unavailable()
    }

    async fn recheck(&self, _plugin: &Identifier, _item: ItemRef) -> ServiceResult<()> {
        unavailable()
    }
}

/// A host without these services.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoServices;

impl RecordsService for NoServices {}
impl MailJobsService for NoServices {}
impl DataService for NoServices {}
impl PackagesService for NoServices {}
impl ContentService for NoServices {}
impl VisitorsService for NoServices {}
impl OutsideService for NoServices {}

/// The services of one host.
#[derive(Clone)]
pub struct HostServices {
    pub records: Arc<dyn RecordsService>,
    pub mail_jobs: Arc<dyn MailJobsService>,
    pub data: Arc<dyn DataService>,
    pub packages: Arc<dyn PackagesService>,
    pub content: Arc<dyn ContentService>,
    pub visitors: Arc<dyn VisitorsService>,
    pub outside: Arc<dyn OutsideService>,
}

impl Default for HostServices {
    fn default() -> Self {
        Self {
            records: Arc::new(NoServices),
            mail_jobs: Arc::new(NoServices),
            data: Arc::new(NoServices),
            packages: Arc::new(NoServices),
            content: Arc::new(NoServices),
            visitors: Arc::new(NoServices),
            outside: Arc::new(NoServices),
        }
    }
}

impl std::fmt::Debug for HostServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostServices").finish_non_exhaustive()
    }
}
