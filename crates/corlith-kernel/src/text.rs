//! Text formats, wired from `corlith-text`: formatted text as a field type, end to end.
//!
//! * **Formats are configuration** (`text.format.<name>` documents, exported and imported
//!   like subtypes, owned by the restricted `text.administer`). The built-in formats
//!   (`plain`, `basic`, `rich`, `markdown`) are installed once by the [`TextModule`]. Every
//!   stored format is compiled with [`TextFormat::compile`] when the application starts: a
//!   format that does not compile stops the start (no looser format is ever used instead),
//!   and so does one whose images come from a host `text.image_hosts` does not list.
//! * **Who may use a format** is the permission [`TextFormat::permission_name`]
//!   (`text.format.<name>.use`), declared for every stored format. A format that keeps
//!   nothing beyond [`Policy::basic`] is an ordinary permission (`plain` and `basic` are
//!   granted to every signed-in user when the module is installed); any other (`rich`,
//!   `markdown`: images, tables, ...) is *restricted*, so only administrators grant it,
//!   never to visitors who are not signed in, and to every signed-in user only with
//!   confirmation — the rules of every restricted permission (`crate::governance`).
//! * **Changing a format** goes through the authority gate ([`save_format`]): under its
//!   lock, audited as `text.format.update` with what changed. A change that lets authors do
//!   more ([`TextFormat::widening`]: new elements, attributes, schemes, image hosts, larger
//!   limits, markup no longer escaped) needs full authority, as granting a restricted
//!   permission or a plugin capability one does not hold does. Configuration imports of
//!   `text.format.*` follow the same rule ([`check_import`]).
//! * **Saving formatted text** (`formatted_text` fields, [`FormattedText`]) is checked on
//!   `entity.validate`, for every write path: the format must exist, the author must hold
//!   its permission, and the text must render within the format's limits (errors are the
//!   author's, never quoting the text). The author is the principal of the
//!   [`EntityAccess`](crate::EntityAccess) operation ([`as_author`]); compiled-in code may
//!   write as the site ([`as_site`]); a write with no author — a plugin's, or one made by a
//!   handler nested inside another save — may keep a stored value but not write a new one.
//!   A value equal to one already stored in the field (same text, same format) is kept
//!   without the permission: a format someone else chose stays, and is still rendered.
//! * **Rendering** ([`TextService::render`]) runs the format's filters and sanitiser and
//!   yields `SafeHtml`, cached in the `text` bin under `<cache_key>:<digest of the text>`
//!   and read back only through [`CompiledFormat::restore`]. A format change changes its
//!   `cache_key`; a content change changes the digest: neither can serve stale output, so
//!   this cache relies on no entity invalidation at all (see `docs/ARCHITECTURE.md`).
//!   Output reaches pages only as the typed `SafeHtml` prop the frontend's one
//!   `FormattedText` component renders as element content (eighth review Y4).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use corlith_auth::{AUTHENTICATED_ROLE, Principal};
use corlith_cache::{CacheBin, Computed, Tag};
use corlith_core::settings::TextSettings;
use corlith_core::{
    Error, HookBus, Identifier, Permission, PermissionRegistry, Result, Settings, Text,
    ValidationErrors, handler_fn, msg,
};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_entity::{
    Cardinality, ConfigSchema, ConfigStore, EntityHook, FORMATTED_TEXT, FormattedText, Subtype,
    SubtypeStore, hook_depth,
};
use corlith_text::policy::is_image_host;
use corlith_text::{CompiledFormat, FilterRegistry, SafeHtml, TextError, TextFormat};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, Authority, Target};
use crate::module::Module;

/// The text module's name, provider of its permissions and hook handlers (reserved).
pub const TEXT_MODULE: &str = "text";
/// Who administers text formats (restricted).
pub const TEXT_ADMINISTER: &str = "text.administer";
/// Prefix of the format documents: `text.format.<name>`.
pub const FORMAT_PREFIX: &str = "text.format.";
/// Audit actions.
pub const FORMAT_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::TEXT_FORMAT_UPDATE;
pub const FORMAT_INSTALL: crate::governance::AuditAction =
    crate::governance::actions::TEXT_FORMAT_INSTALL;
/// Why a limited actor may not make a format more permissive, in the request's language.
pub fn loosen_by_admins() -> String {
    Text::from(msg!("kernel-text-loosen-by-admins")).current()
}
/// Characters of a teaser ([`TextService::teaser`]).
pub const TEASER_CHARS: usize = 300;
/// Previews per account: a burst, then one per this many milliseconds.
pub const PREVIEW_BURST: f64 = 10.0;
pub const PREVIEW_INTERVAL_MS: f64 = 2_000.0;
/// The bin rendered text is cached in.
const RENDER_BIN: &str = "text";
/// Rendered text kept in this process's memory, in bytes of markup (ninth review Z7): a page
/// served from the page cache reads its formatted text from here, with no sanitiser pass.
pub const MEMORY_BYTES: usize = 32 * 1024 * 1024;
/// Sanitiser passes (renders, reads of the shared cache, teasers) running at once in this
/// process, off the async executor (ninth review Z7).
pub const RENDER_PERMITS: usize = 4;
/// The kernel bin key of the stored format documents.
const FORMATS_KEY: &str = "text.formats";

/// The config document of format `name`.
pub fn format_document(name: &str) -> String {
    format!("{FORMAT_PREFIX}{name}")
}

/// Declares `text.administer` and the built-in formats' permissions; installs the built-in
/// formats and the default grants once (see the module documentation).
#[derive(Debug, Clone, Copy, Default)]
pub struct TextModule;

#[async_trait]
impl Module for TextModule {
    fn name(&self) -> &'static str {
        TEXT_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    fn permissions(&self) -> Vec<Permission> {
        let mut permissions = vec![administer_permission()];
        // Built-in formats always compile (a unit test proves it).
        permissions.extend(
            TextFormat::built_in()
                .unwrap_or_default()
                .iter()
                .map(format_permission),
        );
        permissions
    }

    async fn install(&self, ctx: &AppContext) -> Result<()> {
        install_formats(ctx).await?;
        for name in ["plain", "basic"] {
            let format = TextFormat::built_in()?
                .into_iter()
                .find(|format| format.name.as_str() == name)
                .ok_or_else(|| Error::internal("built-in format missing"))?;
            crate::governance::grant(
                ctx,
                &Actor::system(),
                AUTHENTICATED_ROLE,
                &format.permission_name(),
                false,
            )
            .await?;
        }
        Ok(())
    }
}

fn administer_permission() -> Permission {
    Permission::new(
        TEXT_MODULE,
        TEXT_ADMINISTER,
        msg!("kernel-text-permission-administer"),
    )
    .description(msg!("kernel-text-permission-administer-description"))
    .restricted()
}

/// The permission of `format`: restricted unless it keeps nothing beyond basic HTML.
pub fn format_permission(format: &TextFormat) -> Permission {
    let permission = Permission::new(
        TEXT_MODULE,
        format.permission_name(),
        msg!("kernel-text-permission-use", label = format.label.clone()),
    );
    if format.policy.within_basic() {
        permission.description(msg!("kernel-text-permission-use-description"))
    } else {
        permission
            .description(msg!("kernel-text-permission-use-wide-description"))
            .restricted()
    }
}

/// `[text]` checked before anything starts: every image host is a plain host name.
pub fn plan(settings: &Settings) -> Result<()> {
    for host in &settings.text.image_hosts {
        if !is_image_host(host) {
            return Err(Error::config(format!(
                "text.image_hosts: `{host}` is not a host name (lower case, optionally \
                 with :port; no scheme or path)"
            )));
        }
    }
    Ok(())
}

/// Problems with `format` beyond its own validation: images from a host the site does not
/// allow (`text.image_hosts`).
fn site_problems(format: &TextFormat, settings: &TextSettings) -> Option<Text> {
    let outside: Vec<&str> = format
        .policy
        .images
        .hosts
        .iter()
        .filter(|host| !settings.image_hosts.contains(host))
        .map(String::as_str)
        .collect();
    (!outside.is_empty())
        .then(|| msg!("kernel-text-image-hosts", hosts = outside.join(", ")).into())
}

// ---------------------------------------------------------------------------------------
// The author of a save
// ---------------------------------------------------------------------------------------

/// Who writes formatted text in the current entity operation.
#[derive(Debug, Clone)]
pub(crate) enum AuthorKind {
    Principal(Box<Principal>),
    Site,
    /// A package, whose text is in this format and no other (none: it writes no text).
    Package(Option<String>),
}

#[derive(Debug, Clone)]
struct Author {
    kind: AuthorKind,
    /// The entity nesting depth the author was set at: only the operation started there
    /// (one level deeper) is theirs, not saves its hook handlers make.
    depth: u32,
    /// The account of a [`AuthorKind::Principal`] and all that is recorded of it.
    by: Option<ActingAccount>,
}

/// An account that acts, with the whole of what a record names of it: the front, the token and
/// the agent it acts through (seventy-second review BM3: a record derived from the account's id
/// alone called an agent's change its owner's own).
#[derive(Debug, Clone)]
pub(crate) struct ActingAccount {
    pub id: uuid::Uuid,
    pub recorded: crate::governance::Recorded,
}

impl ActingAccount {
    /// Of `principal`, as the save or request in progress names it; none without an account.
    pub(crate) fn of(principal: &Principal) -> Option<Self> {
        principal.user_id().map(|id| Self {
            id,
            recorded: crate::governance::author_of(principal).recorded(),
        })
    }
}

tokio::task_local! {
    static AUTHOR: Author;
}

/// Run the entity operation `work` with `principal` as the author of its formatted text.
pub async fn as_author<F: Future>(principal: &Principal, work: F) -> F::Output {
    AUTHOR
        .scope(
            Author {
                kind: AuthorKind::Principal(Box::new(principal.clone())),
                depth: hook_depth(),
                by: ActingAccount::of(principal),
            },
            work,
        )
        .await
}

/// Run the entity operation `work` as the site itself (compiled-in code: every format).
pub async fn as_site<F: Future>(work: F) -> F::Output {
    AUTHOR
        .scope(
            Author {
                kind: AuthorKind::Site,
                depth: hook_depth(),
                by: None,
            },
            work,
        )
        .await
}

/// Run the entity operation `work` as a package whose formatted text is in `format`, which an
/// administrator chose for it. It is the author of nothing else: files and compositions are
/// judged as for a save without one.
pub(crate) async fn as_package<F: Future>(format: Option<&str>, work: F) -> F::Output {
    AUTHOR
        .scope(
            Author {
                kind: AuthorKind::Package(format.map(str::to_owned)),
                depth: hook_depth(),
                by: None,
            },
            work,
        )
        .await
}

/// The author of the operation being validated, if it is the one the author started.
pub(crate) fn current_author() -> Option<AuthorKind> {
    AUTHOR
        .try_with(|author| (hook_depth() == author.depth + 1).then(|| author.kind.clone()))
        .ok()
        .flatten()
}

/// The account of the entity operation running in this task, at any depth: the operation
/// that what runs here was caused within; `None` for the site and outside any operation.
pub(crate) fn acting_account() -> Option<ActingAccount> {
    AUTHOR.try_with(|author| author.by.clone()).ok().flatten()
}

/// The account that authored the entity operation running at this very depth (as
/// [`current_author`]: not an operation further out whose hook handler made this one); `None`
/// for the site, a hook handler's own save and outside any operation (twenty-sixth review S3).
pub(crate) fn author_account() -> Option<ActingAccount> {
    current_author().and_then(|_| acting_account())
}

pub(crate) fn may_use(author: &AuthorKind, format: &TextFormat) -> bool {
    match author {
        AuthorKind::Site => true,
        AuthorKind::Principal(principal) => principal.can(&format.permission_name()),
        AuthorKind::Package(chosen) => chosen.as_deref() == Some(format.name.as_str()),
    }
}

// ---------------------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------------------

/// The compiled formats of one set of stored documents.
#[derive(Debug, Default)]
struct Table {
    /// Digest of the documents these were compiled from.
    digest: String,
    /// Digest of what decides their output ([`FormatsNow::state`]).
    state: String,
    formats: BTreeMap<String, Arc<CompiledFormat>>,
}

/// Per-account token buckets (per process): `burst` requests at once, then one every
/// `interval_ms`. Used for text previews and by the editorial module (autosave, preview).
/// Timed by a monotonic reading of the kernel's clock ([`crate::AppContext::clock`]).
#[derive(Debug)]
pub(crate) struct PreviewLimiter {
    buckets: Mutex<HashMap<Uuid, (f64, Duration)>>,
    burst: f64,
    interval_ms: f64,
}

impl Default for PreviewLimiter {
    fn default() -> Self {
        Self::new(PREVIEW_BURST, PREVIEW_INTERVAL_MS)
    }
}

impl PreviewLimiter {
    pub(crate) fn new(burst: f64, interval_ms: f64) -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            burst,
            interval_ms,
        }
    }

    /// Take one request from `account`'s bucket at `now` (the kernel clock's monotonic
    /// reading); false when it is empty.
    pub(crate) fn admit(&self, account: Uuid, now: Duration) -> bool {
        let (burst, interval) = (self.burst, self.interval_ms);
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if buckets.len() > 10_000 {
            buckets.retain(|_, (tokens, at)| {
                *tokens + now.saturating_sub(*at).as_millis() as f64 / interval < burst
            });
        }
        let (tokens, at) = buckets.entry(account).or_insert((burst, now));
        let refill = now.saturating_sub(*at).as_millis() as f64 / interval;
        *tokens = (*tokens + refill).min(burst);
        *at = now;
        if *tokens < 1.0 {
            return false;
        }
        *tokens -= 1.0;
        true
    }
}

/// Rendered text by `<cache_key>:<digest of the text>`, least recently used evicted past
/// [`MEMORY_BYTES`]. In memory, `SafeHtml` never crosses a trust boundary, so it is not
/// sanitised again; a format change changes its `cache_key`, so nothing stale is read.
#[derive(Debug, Default)]
struct Memory {
    entries: HashMap<String, (SafeHtml, u64)>,
    bytes: usize,
    clock: u64,
}

impl Memory {
    fn get(&mut self, key: &str) -> Option<SafeHtml> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(key).map(|(html, used)| {
            *used = clock;
            html.clone()
        })
    }

    /// What one entry counts against [`MEMORY_BYTES`]: its markup, its key and some overhead,
    /// so many small entries are bounded too.
    fn size(key: &str, html: &SafeHtml) -> usize {
        key.len() + html.len() + 64
    }

    fn put(&mut self, key: String, html: SafeHtml) {
        let size = Self::size(&key, &html);
        if size > MEMORY_BYTES / 8 {
            return;
        }
        self.clock += 1;
        self.bytes += size;
        if let Some((old, _)) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(Self::size(&key, &old));
        }
        self.entries.insert(key, (html, self.clock));
        while self.bytes > MEMORY_BYTES {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((gone, _)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(Self::size(&oldest, &gone));
            }
        }
    }
}

/// What this process's text service did (for tests and measurements).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStats {
    /// Sanitiser passes: renders, and reads of the shared cache sanitised again.
    pub sanitiser_passes: u64,
    /// Rendered text served from this process's memory.
    pub memory_hits: u64,
}

/// A format as an author picks it: the formats the form offers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FormatChoice {
    pub name: String,
    pub label: String,
    /// Whether the principal may write in it (a stored value in another format is shown,
    /// and kept unchanged, but cannot be written anew).
    pub permitted: bool,
}

/// Text formats of one application (cheap to clone).
#[derive(Debug, Clone)]
pub struct TextService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    settings: TextSettings,
    origin: String,
    filters: FilterRegistry,
    config: ConfigStore,
    subtypes: SubtypeStore,
    permissions: Arc<PermissionRegistry>,
    /// The stored documents, cached until an authority change (every format change is one).
    document_cache: CacheBin,
    /// Rendered output.
    rendered: CacheBin,
    /// The compiled formats (shared with [`FormatsNow`] handles).
    table: Arc<RwLock<Arc<Table>>>,
    previews: PreviewLimiter,
    /// The kernel's clock, which times the previews' budget.
    clock: Arc<dyn corlith_cache::Clock>,
    translations: crate::language::configuration::ConfigTranslations,
    /// Digest of the documents the format permissions were last declared from.
    declared: Mutex<String>,
    memory: Mutex<Memory>,
    permits: Arc<tokio::sync::Semaphore>,
    passes: std::sync::atomic::AtomicU64,
    memory_hits: std::sync::atomic::AtomicU64,
}

/// What [`TextService::new`] needs.
pub(crate) struct TextWiring {
    pub settings: TextSettings,
    pub config: ConfigStore,
    pub subtypes: SubtypeStore,
    pub permissions: Arc<PermissionRegistry>,
    pub document_cache: CacheBin,
    pub cache: corlith_cache::Cache,
    pub clock: Arc<dyn corlith_cache::Clock>,
    /// The site's own origin: links to it are its own.
    pub origin: String,
    /// The labels formats are offered by, in the request's language.
    pub translations: crate::language::configuration::ConfigTranslations,
}

impl TextService {
    pub(crate) fn new(wiring: TextWiring) -> Result<Self> {
        let service = Self {
            inner: Arc::new(Inner {
                settings: wiring.settings,
                origin: wiring.origin,
                filters: FilterRegistry::new(),
                config: wiring.config,
                subtypes: wiring.subtypes,
                permissions: wiring.permissions,
                document_cache: wiring.document_cache,
                rendered: wiring.cache.bin(Identifier::new(RENDER_BIN)?),
                table: Arc::default(),
                previews: PreviewLimiter::default(),
                clock: wiring.clock,
                translations: wiring.translations,
                declared: Mutex::new(String::new()),
                memory: Mutex::new(Memory::default()),
                permits: Arc::new(tokio::sync::Semaphore::new(RENDER_PERMITS)),
                passes: std::sync::atomic::AtomicU64::new(0),
                memory_hits: std::sync::atomic::AtomicU64::new(0),
            }),
        };
        service.inner.config.register_schema(Arc::new(FormatSchema {
            settings: service.inner.settings.clone(),
            filters: service.inner.filters.clone(),
        }));
        Ok(service)
    }

    /// The `[text]` settings.
    pub fn settings(&self) -> &TextSettings {
        &self.inner.settings
    }

    /// Register the `entity.validate` handler that checks formatted text on every save.
    pub(crate) fn register_hooks(&self, hooks: &HookBus) {
        let service = self.clone();
        hooks.register(
            EntityHook::Validate.name(),
            TEXT_MODULE,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let service = service.clone();
                async move { service.validate_payload(&payload).await }
            }),
        );
    }

    /// Compile every stored format and declare their permissions: at start, where a format
    /// that does not compile stops the application.
    pub(crate) async fn start(&self) -> Result<()> {
        let documents = self.inner.config.list(FORMAT_PREFIX).await?;
        let table = self.compile_all(&documents).map_err(|error| {
            Error::config(format!("text formats: {error}; the site does not start"))
        })?;
        *self
            .inner
            .table
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(table);
        self.sync_permissions().await
    }

    fn compile_all(&self, documents: &BTreeMap<String, Value>) -> Result<Table> {
        let mut formats = BTreeMap::new();
        for (name, data) in documents {
            let format = parse_document(name, data)
                .map_err(|error| Error::config(format!("{name}: {error}")))?;
            if let Some(problem) = site_problems(&format, &self.inner.settings) {
                return Err(Error::config(format!("{name}: {problem}")));
            }
            let compiled = format
                .compile(&self.inner.filters)
                .map_err(|error| Error::config(format!("{name}: {error}")))?;
            let compiled = compiled.on_site(&self.inner.origin);
            formats.insert(format.name.to_string(), Arc::new(compiled));
        }
        let mut state = Sha256::new();
        for (name, format) in &formats {
            state.update(format!("{name}:{};", format.rendering()));
        }
        Ok(Table {
            digest: digest_documents(documents)?,
            state: hex::encode(state.finalize()),
            formats,
        })
    }

    async fn load_documents(&self) -> Result<BTreeMap<String, Value>> {
        let tags = || -> Result<Vec<Tag>> {
            Ok(vec![
                Tag::config(FORMATS_KEY)?,
                crate::pages::authority_tag()?,
            ])
        };
        let cached = self
            .inner
            .document_cache
            .get_or_compute_json(FORMATS_KEY, || async {
                Ok(Computed::value(
                    self.inner.config.list(FORMAT_PREFIX).await?,
                    tags()?,
                ))
            })
            .await;
        match cached {
            Ok(Some(documents)) => Ok(documents),
            Ok(None) => self.inner.config.list(FORMAT_PREFIX).await,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the text formats directly");
                self.inner.config.list(FORMAT_PREFIX).await
            }
        }
    }

    /// The formats as stored now (recompiled when another change, on any instance, stored
    /// different ones). A stored format that no longer compiles is an error: nothing falls
    /// back to another format.
    async fn table(&self) -> Result<Arc<Table>> {
        let documents = self.load_documents().await?;
        let digest = digest_documents(&documents)?;
        {
            let table = self
                .inner
                .table
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if table.digest == digest {
                return Ok(Arc::clone(&table));
            }
        }
        // Another instance stored different formats: their permissions follow (ninth review
        // Z6), whether or not they compile here.
        if let Err(error) = self.declare(&documents) {
            tracing::error!(%error, "could not re-declare the text format permissions");
        }
        let table = Arc::new(self.compile_all(&documents)?);
        *self
            .inner
            .table
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::clone(&table);
        Ok(table)
    }

    /// The formats as this process last compiled them, as a handle that reads nothing and holds
    /// nothing else of the service ([`FormatsNow`]).
    pub(crate) fn formats_now(&self) -> FormatsNow {
        FormatsNow(Arc::clone(&self.inner.table))
    }

    /// The formats as stored at this moment, compiled, whatever this process or a cache holds.
    pub(crate) async fn stored(&self) -> Result<FormatsNow> {
        let documents = self.inner.config.list(FORMAT_PREFIX).await?;
        let table = self.compile_all(&documents)?;
        Ok(FormatsNow(Arc::new(RwLock::new(Arc::new(table)))))
    }

    /// Every stored format, compiled, by name.
    pub async fn formats(&self) -> Result<Vec<Arc<CompiledFormat>>> {
        Ok(self.table().await?.formats.values().cloned().collect())
    }

    /// The format `name`, compiled.
    pub async fn format(&self, name: &str) -> Result<Arc<CompiledFormat>> {
        self.table()
            .await?
            .formats
            .get(name)
            .cloned()
            .ok_or_else(|| Error::not_found("text format"))
    }

    /// Re-declare the permission of every stored format (and `text.administer`).
    pub(crate) async fn sync_permissions(&self) -> Result<()> {
        let documents = self.load_documents().await?;
        self.declare(&documents)
    }

    /// Re-declare the format permissions from the documents stored as `db` sees them: run by
    /// the authority gate whenever it is taken (in its transaction), so whether a format's
    /// permission is restricted is decided by the shared configuration at the moment of the
    /// check, whichever instance changed the format (ninth review Z6).
    pub(crate) async fn declare_from(&self, db: corlith_db::Db) -> Result<()> {
        let documents = self.inner.config.on(db).list(FORMAT_PREFIX).await?;
        self.declare(&documents)
    }

    /// Declare `text.administer` and the permission of every format in `documents` (and no
    /// other format's), unless they were last declared from the same documents. Whether a
    /// permission is restricted needs only the format's policy, so a document that does not
    /// compile here is still declared; one that does not even parse declares nothing.
    fn declare(&self, documents: &BTreeMap<String, Value>) -> Result<()> {
        let digest = digest_documents(documents)?;
        let mut declared = self
            .inner
            .declared
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *declared == digest {
            return Ok(());
        }
        let mut permissions = vec![administer_permission()];
        for (name, data) in documents {
            match parse_document(name, data) {
                Ok(format) => permissions.push(format_permission(&format)),
                Err(error) => {
                    tracing::warn!(document = %name, %error, "a text format document does not parse; its permission is not declared");
                }
            }
        }
        self.inner
            .permissions
            .replace_provider(TEXT_MODULE, permissions)?;
        *declared = digest;
        Ok(())
    }

    /// The formats offered to `principal` in a form: every format, marked with whether the
    /// principal may write in it. A translated label is followed by the format's own name in
    /// brackets, since a translator may say anything in it (seventy-eighth review BS18). No two
    /// are offered by one label: those that would be bear the label they were given, with
    /// their name in brackets (BS13).
    pub async fn choices(&self, principal: &Principal) -> Result<Vec<FormatChoice>> {
        let mut choices = Vec::new();
        let mut plain = Vec::new();
        for format in self.formats().await?.iter() {
            // Its label in the request's language (configuration translation).
            let document = format!("{FORMAT_PREFIX}{}", format.format().name);
            let shown = self
                .inner
                .translations
                .shown(&document, format.format().clone())
                .await;
            choices.push(FormatChoice {
                name: format.format().name.to_string(),
                label: shown.label,
                permitted: principal.can(&format.permission_name()),
            });
            plain.push(format.format().label.clone());
        }
        tell_apart(&mut choices, &plain);
        Ok(choices)
    }

    // -- rendering -------------------------------------------------------------------

    /// `text` rendered by its format, from the cache when it was rendered before (read back
    /// through [`CompiledFormat::restore`]). Text whose format no longer exists or that no
    /// longer renders (a limit was lowered) is shown escaped as plain text — never through a
    /// looser format.
    pub async fn render(&self, text: &FormattedText) -> SafeHtml {
        self.shown(text, false).await
    }

    /// [`render`](Self::render), of what a visitor wrote: search engines are told so of its links
    /// that leave the site, whatever the format says of others.
    pub async fn render_of_visitor(&self, text: &FormattedText) -> SafeHtml {
        self.shown(text, true).await
    }

    async fn shown(&self, text: &FormattedText, by_visitor: bool) -> SafeHtml {
        match self.try_render(text, by_visitor).await {
            Ok(html) => html,
            Err(error) => {
                tracing::warn!(format = %text.format, %error, "formatted text could not be rendered; shown as plain text");
                corlith_text::escape(&text.value)
            }
        }
    }

    async fn try_render(&self, text: &FormattedText, by_visitor: bool) -> Result<SafeHtml> {
        let mut format = self.format(text.format.as_str()).await?;
        if by_visitor {
            format = Arc::new(format.by_visitor());
        }
        // A preview's text is unsaved and changes with every keystroke: rendered directly,
        // never kept in the shared render cache or this process's memory (twelfth review C8).
        if crate::display::is_preview() {
            return self
                .sanitise(&format, Pass::Render(text.value.clone()))
                .await;
        }
        let key = format!(
            "{}:{}",
            format.cache_key(),
            hex::encode(Sha256::digest(text.value.as_bytes()))
        );
        if let Some(html) = self
            .inner
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            self.inner
                .memory_hits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Ok(html);
        }
        let document = format_document(text.format.as_str());
        // What this call rendered itself, if it did: used as it is, not read back.
        let fresh: Mutex<Option<SafeHtml>> = Mutex::new(None);
        let cached = self
            .inner
            .rendered
            .get_or_compute(&key, || async {
                let html = self
                    .sanitise(&format, Pass::Render(text.value.clone()))
                    .await?;
                *fresh.lock().unwrap_or_else(PoisonError::into_inner) = Some(html.clone());
                Ok(Computed::value(
                    html.into_string().into_bytes(),
                    vec![Tag::config(&document)?],
                ))
            })
            .await;
        let rendered_here = fresh.into_inner().unwrap_or_else(PoisonError::into_inner);
        let html = match (cached, rendered_here) {
            (Ok(_), Some(html)) => html,
            // Cached text is data: it becomes `SafeHtml` only by being sanitised again.
            (Ok(Some(bytes)), None) => {
                let stored = String::from_utf8(bytes).map_err(Error::internal)?;
                self.sanitise(&format, Pass::Restore(stored)).await?
            }
            (Ok(None), None) => {
                self.sanitise(&format, Pass::Render(text.value.clone()))
                    .await?
            }
            (Err(Error::Validation(errors)), _) => return Err(Error::Validation(errors)),
            (Err(error), _) => {
                tracing::warn!(%error, "the text cache failed; rendering directly");
                self.sanitise(&format, Pass::Render(text.value.clone()))
                    .await?
            }
        };
        self.inner
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put(key, html.clone());
        Ok(html)
    }

    /// One sanitiser pass of `format`, on the blocking pool and at most [`RENDER_PERMITS`]
    /// at once (ninth review Z7): the async executor's threads never run it.
    async fn sanitise(&self, format: &Arc<CompiledFormat>, pass: Pass) -> Result<SafeHtml> {
        let _permit = Arc::clone(&self.inner.permits)
            .acquire_owned()
            .await
            .map_err(Error::internal)?;
        self.inner
            .passes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let format = Arc::clone(format);
        let result = tokio::task::spawn_blocking(move || match pass {
            Pass::Render(text) => format.render(&text),
            Pass::Restore(stored) => format.restore(&stored),
            Pass::Summary(html, max_chars) => format.summary(&html, max_chars),
        })
        .await
        .map_err(Error::internal)?;
        Ok(result?)
    }

    /// What this process's text service did so far.
    pub fn stats(&self) -> TextStats {
        TextStats {
            sanitiser_passes: self.inner.passes.load(std::sync::atomic::Ordering::Relaxed),
            memory_hits: self
                .inner
                .memory_hits
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// A teaser of `text`: its first `max_chars` characters of rendered text, markup kept
    /// (kept in this process's memory as rendered text is).
    pub async fn summary(&self, text: &FormattedText, max_chars: usize) -> SafeHtml {
        let html = self.render(text).await;
        let Ok(format) = self.format(text.format.as_str()).await else {
            return html;
        };
        let key = format!(
            "summary:{max_chars}:{}:{}",
            format.cache_key(),
            hex::encode(Sha256::digest(text.value.as_bytes()))
        );
        if let Some(teaser) = self
            .inner
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            self.inner
                .memory_hits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return teaser;
        }
        match self
            .sanitise(&format, Pass::Summary(html.clone(), max_chars))
            .await
        {
            Ok(teaser) => {
                self.inner
                    .memory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .put(key, teaser.clone());
                teaser
            }
            Err(_) => html,
        }
    }

    /// The rendered values of `subtype`'s formatted-text fields in `fields`, as page props:
    /// field name → list of `{"safe_html": …}` (one item for a single-valued field). Every
    /// formatted-text field that has a value gets an entry (ninth review Z1): items that are
    /// not formatted text are left out of it rather than passed on, so the page never needs
    /// to fall back to a field value for markup.
    pub async fn rendered_fields(
        &self,
        subtype: &Subtype,
        fields: &Map<String, Value>,
    ) -> Result<Map<String, Value>> {
        let mut out = Map::new();
        for field in formatted_fields(subtype) {
            let Some(value) = fields.get(field.as_str()).filter(|value| !value.is_null()) else {
                continue;
            };
            let mut items = Vec::new();
            for text in values(Some(value)) {
                items
                    .push(serde_json::to_value(self.render(&text).await).map_err(Error::internal)?);
            }
            out.insert(field.to_string(), Value::Array(items));
        }
        Ok(out)
    }

    /// A teaser of the first formatted-text value of `subtype` in `fields`, as a page prop
    /// (`{"safe_html": …}`), if there is one.
    pub async fn teaser(
        &self,
        subtype: &Subtype,
        fields: &Map<String, Value>,
    ) -> Result<Option<Value>> {
        for field in formatted_fields(subtype) {
            if let Some(text) = values(fields.get(field.as_str())).into_iter().next() {
                let teaser = self.summary(&text, TEASER_CHARS).await;
                return Ok(Some(serde_json::to_value(teaser).map_err(Error::internal)?));
            }
        }
        Ok(None)
    }

    /// The server-rendered preview of `value` in `format` for `principal`: the same
    /// permission as saving, rate-limited per account. Errors are keyed `value` (`format`
    /// for a format that does not exist or may not be used).
    pub async fn preview(
        &self,
        principal: &Principal,
        format: &str,
        value: &str,
    ) -> Result<SafeHtml> {
        let account = principal.user_id().ok_or(Error::Unauthenticated)?;
        let compiled = match self.format(format).await {
            Ok(compiled) => compiled,
            Err(Error::NotFound(_)) => {
                return Err(Error::invalid("format", msg!("kernel-text-not-a-format")));
            }
            Err(error) => return Err(error),
        };
        if !principal.can(&compiled.permission_name()) {
            return Err(Error::access_denied(
                Text::from(msg!(
                    "kernel-text-may-not-use",
                    label = compiled.format().label.clone()
                ))
                .current(),
            ));
        }
        if !self
            .inner
            .previews
            .admit(account, self.inner.clock.monotonic())
        {
            return Err(Error::invalid(
                "value",
                msg!("kernel-text-previews-throttled"),
            ));
        }
        compiled
            .render(value)
            .map_err(|error| text_error("value", &error))
    }

    // -- validation on save ---------------------------------------------------------

    /// The `entity.validate` handler: errors for formatted text that may not be saved.
    async fn validate_payload(&self, payload: &Value) -> Result<Value> {
        let (Some(entity_type), Some(subtype)) = (
            payload.get("entity_type").and_then(Value::as_str),
            payload.get("subtype").and_then(Value::as_str),
        ) else {
            return Ok(json!({ "errors": {} }));
        };
        // Every formatted-text value has this shape (the field type refuses any other), so
        // a save without one has nothing to check here (and needs no subtype read).
        let any = payload
            .get("fields")
            .and_then(Value::as_object)
            .is_some_and(|fields| fields.values().any(|value| !values(Some(value)).is_empty()));
        if !any {
            return Ok(json!({ "errors": {} }));
        }
        let subtype = self
            .inner
            .subtypes
            .get(&Identifier::new(entity_type)?, &Identifier::new(subtype)?)
            .await?;
        let fields = formatted_fields(&subtype);
        if fields.is_empty() {
            return Ok(json!({ "errors": {} }));
        }
        let empty = Map::new();
        let new_fields = payload
            .get("fields")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let old_fields = payload
            .get("original")
            .and_then(|original| original.get("fields"))
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let author = current_author();
        let table = self.table().await?;
        let mut errors = ValidationErrors::new();
        for field in fields {
            let key = format!("fields.{field}");
            let multiple = subtype.fields.iter().any(|f| {
                f.name == field && !matches!(f.cardinality, Cardinality::Limited(n) if n.get() == 1)
            });
            let stored = values(old_fields.get(field.as_str()));
            for (index, text) in values(new_fields.get(field.as_str()))
                .into_iter()
                .enumerate()
            {
                let problem = self.problem(&table, author.as_ref(), &text, &stored);
                if let Some(problem) = problem {
                    errors.add(
                        key.clone(),
                        if multiple {
                            msg!(
                                "kernel-text-item-problem",
                                item = index + 1,
                                problem = problem.current()
                            )
                            .into()
                        } else {
                            problem
                        },
                    );
                }
            }
        }
        Ok(json!({ "errors": errors }))
    }

    /// Why `text` may not be saved by `author`, if it may not.
    fn problem(
        &self,
        table: &Table,
        author: Option<&AuthorKind>,
        text: &FormattedText,
        stored: &[FormattedText],
    ) -> Option<Text> {
        // Kept as it was: someone allowed to wrote it.
        if stored.contains(text) {
            return None;
        }
        let Some(format) = table.formats.get(text.format.as_str()) else {
            return Some(msg!("kernel-text-no-format", format = text.format.as_str()).into());
        };
        match author {
            None => {
                return Some(msg!("kernel-text-author").into());
            }
            Some(author) if !may_use(author, format.format()) => {
                return Some(
                    msg!(
                        "kernel-text-format-not-allowed",
                        label = format.format().label.clone()
                    )
                    .into(),
                );
            }
            Some(_) => {}
        }
        match format.render(&text.value) {
            Ok(_) => None,
            Err(error) if error.is_input_error() => Some(error.message().into()),
            Err(error) => {
                tracing::error!(format = %text.format, %error, "a text format failed while validating");
                Some(msg!("kernel-text-render-failed").into())
            }
        }
    }
}

/// The formats as this process last compiled them, without reading anything: for reading what
/// stored text names inside a writing transaction ([`crate::file_uses`]), where loading the
/// formats could wait on that transaction. It holds the compiled table only — not the service,
/// whose configuration store holds what records the names (a cycle would keep a dropped
/// application alive).
#[derive(Debug, Clone)]
pub(crate) struct FormatsNow(Arc<RwLock<Arc<Table>>>);

impl FormatsNow {
    /// The version of the formats as compiled now (the digest of their documents): it changes
    /// whenever a format does.
    pub(crate) fn version(&self) -> String {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .digest
            .clone()
    }

    /// What identifies the formats by what they make of a text: a digest of each one's name,
    /// filters (with their revisions), policy and limits, and of the renderer's revision. The same
    /// on every instance of one build and after a restart; a label changes nothing.
    pub(crate) fn state(&self) -> String {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .state
            .clone()
    }

    /// Format `name`, compiled, if this process knows it.
    pub(crate) fn get(&self, name: &str) -> Option<Arc<CompiledFormat>> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .formats
            .get(name)
            .cloned()
    }
}

/// One sanitiser pass ([`TextService::sanitise`]).
enum Pass {
    Render(String),
    Restore(String),
    Summary(SafeHtml, usize),
}

/// The `formatted_text` fields of `subtype`.
fn formatted_fields(subtype: &Subtype) -> Vec<Identifier> {
    subtype
        .fields
        .iter()
        .filter(|field| field.field_type.as_str() == FORMATTED_TEXT)
        .map(|field| field.name.clone())
        .collect()
}

/// The well-formed formatted-text values of a stored field value (single or list).
fn values(value: Option<&Value>) -> Vec<FormattedText> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(FormattedText::from_value).collect(),
        Some(value) => FormattedText::from_value(value).into_iter().collect(),
        None => Vec::new(),
    }
}

/// A rendering error for the author, keyed `field`: limits are theirs (the message names
/// sizes, never the text); anything else is the site's.
fn text_error(field: &str, error: &TextError) -> Error {
    if error.is_input_error() {
        Error::invalid(field, error.message())
    } else {
        Error::from(error.clone())
    }
}

/// A label as an eye reads it: without the spaces around it, any others as one, in one letter case.
fn read_label(label: &str) -> String {
    let words: Vec<&str> = label.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Give those of `choices` that share a label their `original` one with their name in brackets,
/// and put the name after every other label that is not the `original`; should one of those be
/// another's label in turn, give all of them theirs. Names are unique, so labels that end in them
/// are.
fn tell_apart(choices: &mut [FormatChoice], originals: &[String]) {
    fn shared(choices: &[FormatChoice]) -> Vec<bool> {
        let read: Vec<String> = choices.iter().map(|c| read_label(&c.label)).collect();
        read.iter()
            .map(|label| read.iter().filter(|other| *other == label).count() > 1)
            .collect()
    }
    let named = |choice: &mut FormatChoice, original: &String| {
        choice.label = format!("{original} ({})", choice.name);
    };
    let alike = shared(choices);
    for ((choice, original), alike) in choices.iter_mut().zip(originals).zip(alike) {
        if alike {
            named(choice, original);
        }
    }
    for (choice, original) in choices.iter_mut().zip(originals) {
        let own = format!("({})", choice.name);
        if read_label(&choice.label) != read_label(original) && !choice.label.ends_with(&own) {
            choice.label = format!("{} {own}", choice.label);
        }
    }
    if shared(choices).contains(&true) {
        for (choice, original) in choices.iter_mut().zip(originals) {
            named(choice, original);
        }
    }
}

#[cfg(test)]
tokio::task_local! {
    /// Holds [`deleted_in_use`] when it begins to count, for a test that looks at what else goes
    /// on meanwhile: it waits here twice.
    pub(crate) static COUNT: std::sync::Arc<tokio::sync::Barrier>;
}

/// A warning for each text format among `deleted` (names of configuration documents) that
/// content of the site is still written in: without its format that text is shown as plain text.
/// `documents`: the stored configuration, which names the fields that hold formatted text. An
/// item counts once, for its current or its pending version.
pub(crate) async fn deleted_in_use(
    db: &Db,
    documents: &BTreeMap<String, Value>,
    deleted: &[String],
) -> Result<Vec<String>> {
    let formats: BTreeSet<&str> = deleted
        .iter()
        .filter_map(|name| name.strip_prefix(FORMAT_PREFIX))
        .collect();
    let mut warnings = Vec::new();
    if formats.is_empty() {
        return Ok(warnings);
    }
    #[cfg(test)]
    if let Ok(count) = COUNT.try_with(std::sync::Arc::clone) {
        // It began, and goes on when the test says so.
        count.wait().await;
        count.wait().await;
    }
    let mut used: BTreeMap<&str, BTreeSet<Uuid>> = BTreeMap::new();
    for subtype in documents
        .iter()
        .filter(|(name, _)| name.starts_with("subtype."))
        .filter_map(|(_, data)| serde_json::from_value::<Subtype>(data.clone()).ok())
    {
        let fields = formatted_fields(&subtype);
        if fields.is_empty() {
            continue;
        }
        let mut note = |item: Uuid, stored: &Value| {
            for text in fields
                .iter()
                .flat_map(|field| values(stored.get(field.as_str())))
            {
                if let Some(format) = formats.get(text.format.as_str()) {
                    used.entry(format).or_default().insert(item);
                }
            }
        };
        let mut after = Uuid::nil();
        loop {
            let rows: Vec<(Uuid, Json<Value>, Option<Uuid>)> = db
                .fetch_all(
                    &Query::select()
                        .columns(["id", "fields", "pending_revision_id"])
                        .from("entities")
                        .and_where(Expr::col("entity_type").eq(subtype.entity_type.as_str()))
                        .and_where(Expr::col("subtype").eq(subtype.name.as_str()))
                        .and_where(Expr::col("id").gt(after))
                        .order_by("id", Order::Asc)
                        .limit(200)
                        .to_owned(),
                )
                .await?;
            let Some((last, _, _)) = rows.last() else {
                break;
            };
            after = *last;
            for (item, Json(stored), _) in &rows {
                note(*item, stored);
            }
            let pending: Vec<Uuid> = rows.iter().filter_map(|row| row.2).collect();
            if !pending.is_empty() {
                let waiting: Vec<(Uuid, Json<Value>)> = db
                    .fetch_all(
                        &Query::select()
                            .columns(["entity_id", "fields"])
                            .from("entity_revisions")
                            .and_where(Expr::col("id").is_in(pending))
                            .to_owned(),
                    )
                    .await?;
                for (item, Json(stored)) in &waiting {
                    note(*item, stored);
                }
            }
        }
    }
    for (format, items) in used {
        warnings.push(
            Text::from(msg!(
                "kernel-text-deleted-in-use",
                format = format,
                items = items.len()
            ))
            .current(),
        );
    }
    Ok(warnings)
}

/// Why `overlay`, a translation of `document` into `code`, may not be stored, if `document` is a
/// text format: its label would read like another format's, in the site language or in `code`
/// (forms show the label alone, and formats differ in what they keep; seventy-eighth review
/// BS13). `config`: as it stands under the caller's lock.
pub(crate) async fn label_problem(
    config: &ConfigStore,
    code: &str,
    document: &str,
    overlay: &corlith_entity::config_translation::Overlay,
) -> Result<Option<Text>> {
    if !document.starts_with(FORMAT_PREFIX) {
        return Ok(None);
    }
    let Some(label) = overlay.texts.get("label").map(|label| read_label(label)) else {
        return Ok(None);
    };
    for (name, mut data) in config.list(FORMAT_PREFIX).await? {
        if name == document {
            continue;
        }
        let reads_so = |data: &Value| {
            data.get("label")
                .and_then(Value::as_str)
                .is_some_and(|other| read_label(other) == label)
        };
        let mut taken = reads_so(&data);
        if let Some(other) = config
            .get_as(&corlith_entity::overlay_document(code, &name))
            .await?
        {
            config.localize(&name, &mut data, &other);
            taken |= reads_so(&data);
        }
        if taken {
            return Ok(Some(
                msg!(
                    "kernel-text-label-taken",
                    format = name.trim_start_matches(FORMAT_PREFIX)
                )
                .into(),
            ));
        }
    }
    Ok(None)
}

fn digest_documents(documents: &BTreeMap<String, Value>) -> Result<String> {
    let bytes = serde_json::to_vec(documents).map_err(Error::internal)?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

/// The format document `name` (`text.format.<name>`) as a [`TextFormat`]: unknown keys
/// refused, and its name must be the document's.
fn parse_document(document: &str, data: &Value) -> std::result::Result<TextFormat, Text> {
    let format: TextFormat = serde_json::from_value(data.clone()).map_err(|error| {
        Text::from(msg!(
            "kernel-text-not-a-text-format",
            error = error.to_string()
        ))
    })?;
    if document.strip_prefix(FORMAT_PREFIX) != Some(format.name.as_str()) {
        return Err(msg!(
            "kernel-text-document-name",
            format = format.name.as_str(),
            document = format_document(format.name.as_str())
        )
        .into());
    }
    Ok(format)
}

/// The schema of `text.format.*` documents, checked on import: a text format that
/// compiles, named like its document, whose images come only from `text.image_hosts`.
#[derive(Debug)]
struct FormatSchema {
    settings: TextSettings,
    filters: FilterRegistry,
}

impl ConfigSchema for FormatSchema {
    fn prefix(&self) -> &str {
        FORMAT_PREFIX
    }

    /// Formats are offered by role, not by subtype: they name none.
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    fn translatable(&self, _name: &str, data: &Value) -> Vec<corlith_entity::TranslatableText> {
        let mut members = corlith_entity::Members::new(data);
        members.line(
            "label",
            corlith_entity::config_translation::pointer(&["label"]),
            // The longest a format's own label may be.
            128,
        );
        members.finish()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        let problem = parse_document(name, data).and_then(|format| {
            if let Some(problem) = site_problems(&format, &self.settings) {
                return Err(problem);
            }
            format
                .compile(&self.filters)
                .map(|_| ())
                .map_err(|error| Text::from(error.message()))
        });
        if let Err(problem) = problem {
            errors.add("", problem);
        }
        errors
    }
}

// ---------------------------------------------------------------------------------------
// Changes, through the authority gate
// ---------------------------------------------------------------------------------------

/// Store the built-in formats that are not stored yet (through the gate, audited as
/// `text.format.install`).
async fn install_formats(ctx: &AppContext) -> Result<()> {
    let actor = Actor::system();
    let lock = ctx.governance.lock().await?;
    lock.require(&actor, TEXT_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    for format in TextFormat::built_in()? {
        let document = format_document(format.name.as_str());
        if config.get(&document).await?.is_some() {
            continue;
        }
        config
            .set(
                &document,
                &serde_json::to_value(&format).map_err(Error::internal)?,
            )
            .await?;
        lock.record(
            &actor,
            FORMAT_INSTALL,
            Target::config(&document),
            json!({ "after": format }),
        )
        .await?;
    }
    drop(config);
    lock.release().await?;
    ctx.text.sync_permissions().await
}

/// What [`save_format`] stored and how it widened the format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFormat {
    pub format: TextFormat,
    /// What the change lets authors do that they could not before (empty: it narrowed).
    pub widening: Vec<String>,
}

/// Replace the stored format `format.name` with `format` (its label, filters, policy,
/// limits and marker; the version moves on by one when anything changed) as `actor`, under
/// the authority gate: `text.administer` is needed, and full authority when the change
/// widens the format ([`loosen_by_admins`]). Audited as `text.format.update` with the
/// format before and after and the widening. Errors of the format itself are keyed
/// `format`.
pub async fn save_format(
    ctx: &AppContext,
    actor: &Actor,
    format: TextFormat,
) -> Result<SavedFormat> {
    let document = format_document(format.name.as_str());
    if let Some(problem) = site_problems(&format, ctx.text.settings()) {
        return Err(Error::invalid("format", problem));
    }
    let lock = ctx.governance.lock().await?;
    let authority = lock.require(actor, TEXT_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = match config.get(&document).await? {
        Some(data) => {
            parse_document(&document, &data).map_err(|error| Error::config(error.to_string()))?
        }
        None => return Err(Error::not_found("text format")),
    };
    let mut after = format;
    after.version = before.version;
    if after == before {
        drop(config);
        lock.release().await?;
        return Ok(SavedFormat {
            format: before,
            widening: Vec::new(),
        });
    }
    after.version = before.version.saturating_add(1);
    after
        .compile(&ctx.text.inner.filters)
        .map_err(|error| Error::invalid("format", error.message()))?;
    let widening = after.widening(&before);
    if !widening.is_empty() && authority != Authority::Full {
        return Err(Error::access_denied(loosen_by_admins()));
    }
    config
        .set(
            &document,
            &serde_json::to_value(&after).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        FORMAT_UPDATE,
        Target::config(&document),
        json!({ "before": before, "after": after, "widening": widening }),
    )
    .await?;
    // A format made restricted loses the grants that now forbids, in this transaction (ninth
    // review Z6), with its permission declared as stored.
    ctx.text.declare_from(lock.db()).await?;
    crate::governance::revoke_forbidden_locked(&lock, actor).await?;
    lock.release().await?;
    after_change(ctx, &[document]).await;
    Ok(SavedFormat {
        format: after,
        widening,
    })
}

/// After a committed format change: what was rendered from it is dropped, and the
/// permissions follow the formats (grants a format made restricted forbids were revoked in
/// the change's own transaction).
pub(crate) async fn after_change(ctx: &AppContext, documents: &[String]) {
    let mut tags = Vec::new();
    for document in documents.iter().map(String::as_str).chain([FORMATS_KEY]) {
        if let Ok(tag) = Tag::config(document) {
            tags.push(tag);
        }
    }
    if let Err(error) = ctx.cache.invalidate_tags(&tags).await {
        tracing::warn!(%error, "the cache invalidation after a text format change failed; it stays pending");
    }
    if let Err(error) = ctx.text.sync_permissions().await {
        tracing::error!(%error, "could not re-declare the text format permissions");
    }
}

/// A configuration import's text formats (see [`crate::config_transfer`]): a document that
/// widens the stored format of its name, or adds a format that keeps more than plain text
/// (any filter, policy or limit beyond [`TextFormat::plain`]), needs full authority
/// ([`loosen_by_admins`]), as [`save_format`] does.
pub(crate) fn check_import(
    authority: &Authority,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    if *authority == Authority::Full {
        return Ok(());
    }
    for (name, data) in documents {
        if !name.starts_with(FORMAT_PREFIX) {
            continue;
        }
        // Malformed documents are refused by the schema with their own message.
        let Ok(after) = parse_document(name, data) else {
            continue;
        };
        // A new name (or a name an earlier import deleted: ninth review Z5) is judged
        // against plain text, the least any format keeps: a limited actor cannot launder a
        // widening by deleting a format in one import and recreating it in another.
        let wider = match stored.get(name).map(|data| parse_document(name, data)) {
            Some(Ok(before)) => !after.widening(&before).is_empty(),
            Some(Err(_)) => true,
            None => !after.widening(&TextFormat::plain()?).is_empty(),
        };
        if wider {
            return Err(Error::access_denied(
                Text::from(msg!(
                    "kernel-problem-at",
                    key = name.as_str(),
                    problem = loosen_by_admins()
                ))
                .current(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use corlith_text::Policy;

    use super::*;

    #[test]
    fn built_in_permissions_are_restricted_beyond_basic() {
        let permissions = TextModule.permissions();
        let restricted = |id: &str| {
            permissions
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.restricted)
        };
        assert_eq!(restricted(TEXT_ADMINISTER), Some(true));
        assert_eq!(restricted("text.format.plain.use"), Some(false));
        assert_eq!(restricted("text.format.basic.use"), Some(false));
        assert_eq!(restricted("text.format.rich.use"), Some(true));
        assert_eq!(restricted("text.format.markdown.use"), Some(true));
        assert_eq!(permissions.len(), 5);
    }

    #[test]
    fn image_hosts_in_settings_are_checked() {
        let mut settings = Settings::default();
        assert!(plan(&settings).is_ok());
        settings.text.image_hosts = vec!["img.example.org".into()];
        assert!(plan(&settings).is_ok());
        settings.text.image_hosts = vec!["https://img.example.org".into()];
        assert!(plan(&settings).is_err());
        let mut format = TextFormat::rich().expect("built in");
        format.policy.images.hosts.insert("cdn.example.org".into());
        let text = TextSettings {
            image_hosts: vec!["img.example.org".into()],
        };
        assert!(site_problems(&format, &text).is_some_and(|p| p.contains("cdn.example.org")));
        format.policy.images.hosts = ["img.example.org".to_owned()].into();
        assert!(site_problems(&format, &text).is_none());
    }

    #[test]
    fn documents_must_name_their_format() {
        let basic = serde_json::to_value(TextFormat::basic().expect("built in")).expect("json");
        assert!(parse_document("text.format.basic", &basic).is_ok());
        assert!(parse_document("text.format.other", &basic).is_err());
        assert!(parse_document("text.format.basic", &json!({ "name": "basic" })).is_err());
    }

    #[test]
    fn imports_that_widen_need_full_authority() {
        let doc = |format: &TextFormat| serde_json::to_value(format).expect("json");
        let basic = TextFormat::basic().expect("built in");
        let mut wider = basic.clone();
        wider.policy = Policy::rich();
        wider.policy.elements.remove("h1");
        let stored = BTreeMap::from([("text.format.basic".to_owned(), doc(&basic))]);
        let limited = Authority::Limited(BTreeSet::from([TEXT_ADMINISTER.to_owned()]));
        let documents = BTreeMap::from([("text.format.basic".to_owned(), doc(&wider))]);
        assert!(check_import(&limited, &documents, &stored).is_err());
        assert!(check_import(&Authority::Full, &documents, &stored).is_ok());
        let narrower = BTreeMap::from([(
            "text.format.basic".to_owned(),
            doc(&TextFormat::plain()
                .map(|mut f| {
                    f.name = basic.name.clone();
                    f
                })
                .expect("plain")),
        )]);
        assert!(check_import(&limited, &narrower, &stored).is_ok());
        let mut rich = TextFormat::rich().expect("built in");
        rich.name = Identifier::new("fancy").expect("name");
        let new = BTreeMap::from([("text.format.fancy".to_owned(), doc(&rich))]);
        assert!(check_import(&limited, &new, &stored).is_err());
        // Ninth review Z5: a name with no stored format is judged against plain text, so a
        // `basic` an earlier import deleted cannot come back without escaping, with ceiling
        // limits or with filters added.
        let mut recreated = basic.clone();
        recreated.limits = corlith_text::Limits::CEILING;
        let none = BTreeMap::new();
        let again = BTreeMap::from([("text.format.basic".to_owned(), doc(&recreated))]);
        assert!(check_import(&limited, &again, &none).is_err());
        assert!(
            check_import(
                &limited,
                &BTreeMap::from([("text.format.basic".to_owned(), doc(&basic))]),
                &none
            )
            .is_err()
        );
        let mut plain = TextFormat::plain().expect("built in");
        plain.name = Identifier::new("notes").expect("name");
        let plain_new = BTreeMap::from([("text.format.notes".to_owned(), doc(&plain))]);
        assert!(check_import(&limited, &plain_new, &none).is_ok());
        assert!(check_import(&Authority::Full, &again, &none).is_ok());
    }

    #[test]
    fn rendered_text_in_memory_is_bounded_and_least_recently_used_goes_first() {
        let mut memory = Memory::default();
        let big = corlith_text::escape(&"x".repeat(MEMORY_BYTES / 10));
        for n in 0..12 {
            memory.put(format!("k{n}"), big.clone());
            // k0 is used on every page: it stays, the oldest of the others go first.
            assert!(memory.get("k0").is_some());
        }
        assert!(memory.bytes <= MEMORY_BYTES, "{}", memory.bytes);
        assert!(memory.get("k0").is_some(), "recently used is kept");
        assert!(memory.get("k1").is_none(), "least recently used went first");
        assert!(memory.get("k11").is_some());
        let huge = corlith_text::escape(&"x".repeat(MEMORY_BYTES / 4));
        memory.put("huge".into(), huge);
        assert!(
            memory.get("huge").is_none(),
            "one entry never takes most of it"
        );
        memory.put("k11".into(), big);
        assert!(memory.bytes <= MEMORY_BYTES);
    }

    #[test]
    fn previews_are_limited_per_account() {
        let limiter = PreviewLimiter::default();
        let (one, two) = (Uuid::now_v7(), Uuid::now_v7());
        let start = Duration::from_secs(1000);
        for _ in 0..PREVIEW_BURST as usize {
            assert!(limiter.admit(one, start));
        }
        assert!(!limiter.admit(one, start));
        assert!(limiter.admit(two, start));
        let later = start + Duration::from_millis(PREVIEW_INTERVAL_MS as u64);
        assert!(limiter.admit(one, later));
        assert!(!limiter.admit(one, later));
    }
}
