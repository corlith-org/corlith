//! Themes: how the public pages look, from theme packages (`docs/ARCHITECTURE.md`, "Themes,
//! zones and placements").
//!
//! A theme is a package of kind `theme` (`corlith_plugin::PackageKind`): installed, signed,
//! reviewed, staged, enabled, switched between versions and rolled back by the plugin
//! manager and the plugin governance exactly like a plugin, but it carries no code. This
//! module adds what only themes have:
//!
//! * **Checks at install.** A theme package is compiled ([`corlith_theme::CompiledTheme`]:
//!   every file by its contents, every stylesheet through the allow-list filter) before the
//!   manager sees it; one that does not compile is refused with every reason
//!   ([`check_package`]).
//! * **The site's theme** (`theme.site`, configuration owned by `themes.administer`): which
//!   running theme the public pages use, changed only through the authority gate and audited
//!   (`theme.activate`, [`changes`]). A theme that is not running or does not compile is
//!   never used: the built-in look stands in, so a broken or removed theme never stops the
//!   site (nothing is compiled at start) and never stops a page from rendering.
//! * **Settings** (`theme.settings.<id>`): typed tokens held to WCAG AA contrast, the theme's
//!   options and a logo from the media library, through the gate, audited.
//! * **Preview** per session: an account holding `themes.administer` may see any running
//!   theme on the public pages in its own session; visitors, other sessions and the page
//!   cache never do (signed-in visitors are never served from or stored in the page cache,
//!   and the theme reaches a page only through the per-response `theme` shared prop).
//! * **Serving** ([`serve`]): compiled files at `/theme-assets/<id>/<fingerprint>/<path>` and
//!   the token stylesheet at `/theme-tokens/<id>/<fingerprint>.css`, immutable, outside the
//!   session layer, `nosniff`, a sandboxing content security policy.
//!
//! The content security policy of pages is unchanged: theme files are served by this site
//! (`style-src 'self'`, `font-src 'self'`, `img-src 'self'` already cover them), stylesheets
//! may not name any other origin, and nothing a theme supplies is inline or a script.

pub mod changes;
pub mod placements;
pub mod serve;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::request::Parts;
use corlith_auth::Principal;
use corlith_cache::{CacheBin, Computed, Tag};
use corlith_core::{Error, Identifier, Permission, Result, Text, ValidationErrors, msg};
use corlith_entity::ConfigStore;
use corlith_http::inertia::Page;
use corlith_http::session::Session;
use corlith_theme::settings::ThemeSettings;
use corlith_theme::{CompiledTheme, ContentCheck, PageKind, ThemeFile, Zone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::module::Module;
use crate::plugins::Plugins;

/// The module's name (reserved).
pub const THEMES_MODULE: &str = "themes";
/// Choose the site's theme, preview themes, change theme settings (restricted).
pub const THEMES_ADMINISTER: &str = "themes.administer";
/// Configuration documents of this module start with this.
pub const DOCUMENT_PREFIX: &str = "theme.";
/// The site's theme.
pub const SITE_DOCUMENT: &str = "theme.site";
/// The session key of a per-session preview (a theme id).
pub const PREVIEW_KEY: &str = "theme_preview";
/// Where the token stylesheets are served.
pub const TOKENS_MOUNT: &str = "/theme-tokens/";
/// Audit actions.
pub const ACTIVATE: crate::governance::AuditAction = crate::governance::actions::THEME_ACTIVATE;
pub const SETTINGS_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::THEME_SETTINGS_UPDATE;
/// The zones of the built-in look (no theme, or one that cannot be used).
pub const BUILT_IN_ZONES: [Zone; 5] = [
    Zone::Announcement,
    Zone::Header,
    Zone::Navigation,
    Zone::AfterContent,
    Zone::Footer,
];
/// Compiled themes kept in memory (the site's, previews).
const MAX_COMPILED: usize = 4;
/// Token stylesheets kept in memory.
const MAX_TOKENS: usize = 16;
/// How long a theme whose files could not be read stays unused before they are read again (a
/// compile failure is kept: it is the same for the same contents).
const READ_RETRY: std::time::Duration = std::time::Duration::from_secs(30);
/// At most one computation of a missed token stylesheet per this interval per process.
const TOKEN_MISS_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Why theme identities failed: a compile failure for good, a read failure until it may be
/// retried (a transient error must not pin the built-in look until a restart: thirteenth review
/// D15, fourteenth review E12). Bounded: past `MAX_COMPILED * 4` entries it starts afresh.
#[derive(Debug, Default)]
struct Failures(BTreeMap<String, (Vec<Text>, Option<std::time::Instant>)>);

impl Failures {
    fn remember(
        &mut self,
        identity: String,
        problems: Vec<Text>,
        retry_after: Option<std::time::Instant>,
    ) {
        if self.0.len() >= MAX_COMPILED * 4 {
            self.0.clear();
        }
        self.0.insert(identity, (problems, retry_after));
    }

    /// The problems of `identity` while they stand at `now`; a read failure whose time is up is
    /// forgotten (so the files are read again).
    fn known(&mut self, identity: &str, now: std::time::Instant) -> Option<Vec<Text>> {
        match self.0.get(identity) {
            Some((_, Some(retry_after))) if now >= *retry_after => {
                self.0.remove(identity);
                None
            }
            Some((problems, _)) => Some(problems.clone()),
            None => None,
        }
    }

    fn clear(&mut self) {
        self.0.clear();
    }
}

/// Whether the token sheets of theme `id` were computed at decision epoch `epoch` (`known`).
fn known_at(known: &Option<(String, i64)>, id: &str, epoch: i64) -> bool {
    known
        .as_ref()
        .is_some_and(|(theme, at)| theme == id && *at == epoch)
}

/// Whether something last run at `last` may run again at `now` (at most once per
/// `interval`); if so, `now` is recorded.
fn may_run(
    last: &mut Option<std::time::Instant>,
    now: std::time::Instant,
    interval: std::time::Duration,
) -> bool {
    if last.is_some_and(|last| now.duration_since(last) < interval) {
        return false;
    }
    *last = Some(now);
    true
}

/// The `theme.site` document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteTheme {
    /// The theme the public pages use; `None`: the built-in look.
    #[serde(default)]
    pub active: Option<Identifier>,
}

/// The settings document of theme `id`.
pub fn settings_document(id: &Identifier) -> String {
    format!("{}{id}", corlith_theme::SETTINGS_PREFIX)
}

/// The module: its permission (routes are mounted by the application builder, outside the
/// session layer: [`serve::router`]).
#[derive(Debug, Default)]
pub struct ThemesModule;

#[async_trait::async_trait]
impl Module for ThemesModule {
    fn name(&self) -> &'static str {
        THEMES_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            THEMES_MODULE,
            THEMES_ADMINISTER,
            msg!("kernel-themes-permission-administer"),
        )
        .description(msg!("kernel-themes-permission-administer-description"))
        .restricted(),
        Permission::new(
            THEMES_MODULE,
            placements::PLACEMENTS_ADMINISTER,
            msg!("kernel-themes-permission-place"),
        )
        .description(msg!("kernel-themes-permission-place-description"))
        // It controls the text and links around every credential page (thirteenth review D10).
        .restricted(),
    ]
}

/// What the media pipeline says about a theme's files: the same sniffing and the same strict
/// SVG check uploads go through.
#[derive(Debug, Clone, Copy, Default)]
pub struct MediaCheck;

impl ContentCheck for MediaCheck {
    fn sniff(&self, bytes: &[u8]) -> Option<String> {
        match corlith_media::sniff::sniff(bytes) {
            corlith_media::sniff::Sniffed::Known(found) => Some(found.mime.to_owned()),
            _ => None,
        }
    }

    fn svg_problem(&self, bytes: &[u8]) -> Option<String> {
        corlith_media::svg::problem(bytes).map(str::to_owned)
    }
}

/// Check a theme package's declaration and files (everything a compile checks) before it is
/// installed: every problem on `package`.
pub fn check_package(package: &corlith_plugin::Package) -> Result<()> {
    let Some(spec) = &package.manifest.theme else {
        return Err(Error::invalid(
            "package",
            msg!("kernel-themes-no-declaration"),
        ));
    };
    CompiledTheme::compile(
        package.manifest.id.as_str(),
        &package.manifest.version.to_string(),
        spec,
        package.assets(),
        &MediaCheck,
    )
    .map(drop)
    .map_err(|problems| problems_error("package", problems))
}

/// One validation problem per `problems` of a theme, keyed `field`.
fn problems_error(field: &str, problems: Vec<Text>) -> Error {
    let mut errors = ValidationErrors::new();
    for problem in problems {
        errors.add(field, problem);
    }
    Error::Validation(errors)
}

/// A theme compiled from the files of one running version.
#[derive(Debug)]
struct Compiled {
    identity: String,
    theme: Arc<CompiledTheme>,
}

/// A token stylesheet ready to serve, of one running version (`identity`).
#[derive(Debug)]
struct Tokens {
    theme: String,
    identity: String,
    file: Arc<ThemeFile>,
}

/// A theme as a page applies it: compiled, with the site's settings.
#[derive(Debug, Clone)]
pub struct Applied {
    pub theme: Arc<CompiledTheme>,
    pub settings: ThemeSettings,
    pub tokens_url: String,
    /// The credential pages' token stylesheet: colours only (thirteenth review D9).
    pub account_tokens_url: String,
    pub classes: Vec<String>,
}

/// The site's themes (cheap to clone).
#[derive(Clone)]
pub struct ThemeService {
    inner: Arc<Inner>,
}

struct Inner {
    config: ConfigStore,
    plugins: Arc<Plugins>,
    bin: CacheBin,
    compiled: Mutex<Vec<Compiled>>,
    tokens: Mutex<Vec<Tokens>>,
    /// Why an identity did not compile or could not be read (so it is not tried again per
    /// request).
    failures: Mutex<Failures>,
    /// When a request last made this process compute a token stylesheet it did not hold.
    token_misses: Mutex<Option<std::time::Instant>>,
    /// The theme and decision epoch this process last computed the site theme's token sheets
    /// at: a miss at that same epoch names no sheet of the site (fifteenth review F15).
    tokens_known: Mutex<Option<(String, i64)>>,
    /// One compile at a time: concurrent first requests wait for it and then find it compiled
    /// (thirteenth review D15).
    compiling: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for ThemeService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThemeService").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ThemeService {
    pub(crate) fn new(config: ConfigStore, plugins: Arc<Plugins>, bin: CacheBin) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                plugins,
                bin,
                compiled: Mutex::new(Vec::new()),
                tokens: Mutex::new(Vec::new()),
                failures: Mutex::new(Failures::default()),
                token_misses: Mutex::new(None),
                tokens_known: Mutex::new(None),
                compiling: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// A configuration document, cached until it changes (every write passes the authority
    /// gate, which invalidates `kernel:authority`).
    pub(crate) async fn document<T>(&self, name: &str) -> Result<Option<T>>
    where
        T: Serialize + serde::de::DeserializeOwned + Send + 'static,
    {
        let load = || async {
            match self.inner.config.get(name).await? {
                None => Ok::<Option<Value>, Error>(None),
                Some(value) => Ok(Some(value)),
            }
        };
        let tags =
            || -> Result<Vec<Tag>> { Ok(vec![Tag::config(name)?, crate::pages::authority_tag()?]) };
        // A missing document is cached as `null` too (most sites set no theme).
        let value: Value = match self
            .inner
            .bin
            .get_or_compute_json(&format!("doc:{name}"), || async {
                Ok(Computed::value(
                    load().await?.unwrap_or(Value::Null),
                    tags()?,
                ))
            })
            .await
        {
            Ok(Some(value)) => value,
            Ok(None) => load().await?.unwrap_or(Value::Null),
            Err(error) => {
                tracing::warn!(%error, document = name, "the cache failed; reading directly");
                load().await?.unwrap_or(Value::Null)
            }
        };
        Ok(match value {
            Value::Null => None,
            value => match serde_json::from_value(value) {
                Ok(parsed) => Some(parsed),
                Err(error) => {
                    tracing::error!(%error, document = name, "a stored theme document is malformed; ignored");
                    None
                }
            },
        })
    }

    /// The site's theme document (defaults when none was saved).
    pub async fn site_theme(&self) -> Result<SiteTheme> {
        Ok(self.document(SITE_DOCUMENT).await?.unwrap_or_default())
    }

    /// The site's settings of theme `id` (defaults when none were saved).
    pub async fn settings(&self, id: &Identifier) -> Result<ThemeSettings> {
        Ok(self
            .document(&settings_document(id))
            .await?
            .unwrap_or_default())
    }

    /// Theme `id`'s running version, compiled (from memory when it was compiled before).
    /// Not found when `id` is not a running theme; invalid (with every problem) when it
    /// does not compile.
    pub async fn compiled(&self, id: &Identifier) -> Result<Arc<CompiledTheme>> {
        let manager = self.inner.plugins.manager();
        let identity = manager
            .running_identity(id)
            .ok_or_else(|| Error::not_found(format!("running theme `{id}`")))?;
        let known = || -> Option<Result<Arc<CompiledTheme>>> {
            let mut compiled = lock(&self.inner.compiled);
            if let Some(at) = compiled.iter().position(|entry| entry.identity == identity) {
                let entry = compiled.remove(at);
                let theme = Arc::clone(&entry.theme);
                compiled.insert(0, entry);
                return Some(Ok(theme));
            }
            lock(&self.inner.failures)
                .known(&identity, std::time::Instant::now())
                .map(|problems| Err(problems_error("theme", problems)))
        };
        if let Some(known) = known() {
            return known;
        }
        let _compiling = self.inner.compiling.lock().await;
        if let Some(known) = known() {
            return known;
        }
        let files = match manager.theme_files(id).await {
            Ok(files) => files,
            Err(error) => {
                // Unreadable or changed on disk: remembered like a compile failure, so a broken
                // theme is not read again on every page view (thirteenth review D15).
                tracing::error!(theme = %id, %error, "the theme's files cannot be read; it is not used");
                lock(&self.inner.failures).remember(
                    identity,
                    vec![Text::plain(error.to_string())],
                    Some(std::time::Instant::now() + READ_RETRY),
                );
                return Err(error);
            }
        };
        let Some(spec) = files.manifest.theme.clone() else {
            return Err(Error::not_found(format!("running theme `{id}`")));
        };
        let version = files.manifest.version.to_string();
        let id_text = id.to_string();
        let assets = files.files;
        let result = tokio::task::spawn_blocking(move || {
            CompiledTheme::compile(&id_text, &version, &spec, &assets, &MediaCheck)
        })
        .await
        .map_err(Error::internal)?;
        match result {
            Ok(theme) => {
                let theme = Arc::new(theme);
                let mut compiled = lock(&self.inner.compiled);
                compiled.retain(|entry| entry.identity != files.identity);
                compiled.insert(
                    0,
                    Compiled {
                        identity: files.identity,
                        theme: Arc::clone(&theme),
                    },
                );
                compiled.truncate(MAX_COMPILED);
                Ok(theme)
            }
            Err(problems) => {
                let logged: Vec<String> = problems.iter().map(Text::current).collect();
                tracing::error!(theme = %id, problems = %logged.join("; "), "the theme does not compile; it is not used");
                lock(&self.inner.failures).remember(files.identity, problems.clone(), None);
                Err(problems_error("theme", problems))
            }
        }
    }

    /// Whether a request for a token stylesheet this process does not hold may compute the
    /// site theme's now: at most once per [`TOKEN_MISS_INTERVAL`], so requests naming ever new
    /// fingerprints cost one settings read and token computation a second at most (thirteenth
    /// review D15, the tokens residual: fourteenth review E12). A page rendered by this process
    /// holds its own sheet already; this is for sheets another instance rendered.
    ///
    /// A miss for theme `id` at decision epoch `epoch` the process already computed the sheets
    /// at is answered without spending the slot (fifteenth review F15): computing again would
    /// give the same fingerprints, so requests naming random ones cost nothing and cannot use
    /// the slot up for the sheets another instance made after a change (a new epoch).
    pub(crate) fn may_compute_missed_tokens(&self, id: &Identifier, epoch: i64) -> bool {
        // (Only while the sheets computed then are still held: one evicted is computed again.)
        let held = self.running(id.as_str()).is_some_and(|running| {
            lock(&self.inner.tokens)
                .iter()
                .any(|entry| entry.theme == id.as_str() && entry.identity == running)
        });
        if held && known_at(&lock(&self.inner.tokens_known), id.as_str(), epoch) {
            return false;
        }
        may_run(
            &mut lock(&self.inner.token_misses),
            std::time::Instant::now(),
            TOKEN_MISS_INTERVAL,
        )
    }

    /// Record that the site theme `id`'s token sheets were computed at decision epoch `epoch`.
    pub(crate) fn tokens_computed(&self, id: &Identifier, epoch: i64) {
        *lock(&self.inner.tokens_known) = Some((id.to_string(), epoch));
    }

    /// Whether a request for a file of theme `id` that this process has not compiled may
    /// compile it: only the site's theme (bounded: one theme), so requests naming the other
    /// running themes cannot make this process compile them in turn (thirteenth review D15).
    /// A previewed theme is compiled when its preview page is rendered.
    pub(crate) async fn may_compile_on_request(&self, id: &Identifier) -> bool {
        self.site_theme()
            .await
            .is_ok_and(|site| site.active.as_ref() == Some(id))
    }

    fn remember_tokens(&self, id: &Identifier, identity: &str, file: ThemeFile) {
        let mut cached = lock(&self.inner.tokens);
        if !cached.iter().any(|entry| {
            entry.theme == id.as_str()
                && entry.identity == identity
                && entry.file.fingerprint == file.fingerprint
        }) {
            cached.insert(
                0,
                Tokens {
                    theme: id.to_string(),
                    identity: identity.to_owned(),
                    file: Arc::new(file),
                },
            );
            cached.truncate(MAX_TOKENS);
        }
    }

    /// The running version of theme `id` (its identity), if it runs.
    fn running(&self, id: &str) -> Option<String> {
        Identifier::new(id)
            .ok()
            .and_then(|id| self.inner.plugins.manager().running_identity(&id))
    }

    /// Theme `id` with the site's settings applied.
    pub async fn applied(&self, id: &Identifier) -> Result<Applied> {
        let theme = self.compiled(id).await?;
        let identity = self
            .inner
            .plugins
            .manager()
            .running_identity(id)
            .ok_or_else(|| Error::not_found(format!("running theme `{id}`")))?;
        let settings = self.settings(id).await?;
        let tokens = theme.tokens(&settings);
        let tokens_url = format!("{TOKENS_MOUNT}{id}/{}.css", tokens.fingerprint);
        self.remember_tokens(id, &identity, tokens);
        let account = theme.account_tokens(&settings);
        let account_tokens_url = format!("{TOKENS_MOUNT}{id}/{}.css", account.fingerprint);
        self.remember_tokens(id, &identity, account);
        let classes = settings.classes(&theme.spec);
        Ok(Applied {
            theme,
            settings,
            tokens_url,
            account_tokens_url,
            classes,
        })
    }

    /// The compiled file `path` with `fingerprint` of a theme compiled in this process, of
    /// the version that runs now: nothing of a theme disabled, removed or replaced since is
    /// served (thirteenth review D16).
    pub(crate) fn file(&self, id: &str, fingerprint: &str, path: &str) -> Option<ThemeFile> {
        let running = self.running(id)?;
        lock(&self.inner.compiled)
            .iter()
            .filter(|entry| entry.theme.id == id && entry.identity == running)
            .find_map(|entry| entry.theme.file(fingerprint, path).cloned())
    }

    /// The token stylesheet `fingerprint` of theme `id`, if this process made it for the
    /// version that runs now.
    pub(crate) fn tokens_file(&self, id: &str, fingerprint: &str) -> Option<Arc<ThemeFile>> {
        let running = self.running(id)?;
        lock(&self.inner.tokens)
            .iter()
            .find(|entry| {
                entry.theme == id
                    && entry.identity == running
                    && entry.file.fingerprint == fingerprint
            })
            .map(|entry| Arc::clone(&entry.file))
    }

    /// Forget what was compiled (tests; a theme's files changed on disk).
    pub fn forget(&self) {
        lock(&self.inner.compiled).clear();
        lock(&self.inner.tokens).clear();
        lock(&self.inner.failures).clear();
    }

    /// The logo of `settings` as pages show it — a public raster image of the media library,
    /// else nothing —, cached in the kernel's bin with the authority tag: every write of a file
    /// (an upload, a deletion) passes the authority gate, which invalidates that tag in its
    /// transaction, so no instance shows a deleted file's address (twenty-ninth review V5; it
    /// was a lookup of this process's own, kept a minute whatever happened elsewhere).
    async fn logo(&self, media: &crate::media::MediaService, settings: &ThemeSettings) -> Value {
        let Some(id) = settings.logo.as_deref() else {
            return Value::Null;
        };
        match self.public_picture(media, id).await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, "the theme's logo could not be read; none is shown");
                Value::Null
            }
        }
    }

    /// Picture `id` for every page (a theme's logo, the site's icon): `{ url, width, height }`, or
    /// null when it is not a public raster image of the media library. Cached as
    /// [`logo`](Self::logo) says.
    pub(crate) async fn public_picture(
        &self,
        media: &crate::media::MediaService,
        id: &str,
    ) -> Result<Value> {
        let Ok(id) = uuid::Uuid::parse_str(id) else {
            return Ok(Value::Null);
        };
        let look_up = || async {
            match media.files().get(id).await {
                Ok(file)
                    if file.visibility == corlith_media::Visibility::Public
                        && corlith_media::RasterFormat::from_mime(&file.mime).is_some() =>
                {
                    Ok(json!({
                        "url": format!("{}/{}", crate::media::FILES_PATH, file.id),
                        "width": file.width,
                        "height": file.height,
                    }))
                }
                Ok(_) | Err(Error::NotFound(_)) => Ok(Value::Null),
                Err(error) => Err(error),
            }
        };
        self.inner
            .bin
            .get_or_compute_json(&format!("logo:{id}"), || async {
                Ok(Computed::value(
                    look_up().await?,
                    vec![crate::pages::authority_tag()?],
                ))
            })
            .await
            .map(|value| value.unwrap_or(Value::Null))
    }
}

/// The theme a request sees: the session's preview (for an account that may preview), else
/// the site's theme; `None` for the built-in look. Never fails: a theme that cannot be used
/// is logged and the built-in look stands in.
pub async fn for_request(
    ctx: &AppContext,
    parts: &Parts,
    principal: &Principal,
) -> (Option<Applied>, bool) {
    if principal.can(THEMES_ADMINISTER)
        && let Some(session) = parts.extensions.get::<Session>()
        && let Ok(Some(preview)) = session.get::<String>(PREVIEW_KEY).await
        && let Ok(preview) = Identifier::new(preview)
    {
        match ctx.themes.applied(&preview).await {
            Ok(applied) => return (Some(applied), true),
            Err(error) => {
                tracing::warn!(%error, theme = %preview, "the previewed theme cannot be used");
            }
        }
    }
    let site = match ctx.themes.site_theme().await {
        Ok(site) => site,
        Err(error) => {
            tracing::warn!(%error, "could not read the site's theme; the built-in look is used");
            return (None, false);
        }
    };
    let Some(active) = site.active else {
        return (None, false);
    };
    match ctx.themes.applied(&active).await {
        Ok(applied) => (Some(applied), false),
        Err(error) => {
            tracing::warn!(%error, theme = %active, "the site's theme cannot be used; the built-in look is used");
            (None, false)
        }
    }
}

/// Show `theme` (a running theme that compiles) on the public pages of this session only,
/// for an account holding `themes.administer` (checked again on every request). Not
/// audited: nobody else sees anything change. Errors keyed `theme`.
pub async fn start_preview(
    ctx: &AppContext,
    principal: &Principal,
    session: &Session,
    theme: &Identifier,
) -> Result<()> {
    principal.require(THEMES_ADMINISTER)?;
    changes::usable(ctx, theme).await?;
    session
        .insert(PREVIEW_KEY, theme.as_str())
        .await
        .map_err(Error::internal)
}

/// End this session's preview.
pub async fn stop_preview(session: &Session) -> Result<()> {
    session
        .remove::<String>(PREVIEW_KEY)
        .await
        .map(drop)
        .map_err(Error::internal)
}

/// The theme this session previews, if any.
pub async fn previewing(session: &Session) -> Option<String> {
    session.get::<String>(PREVIEW_KEY).await.ok().flatten()
}

/// The `theme` shared prop of a page (docs/PAGES.md, "Themes and zones").
pub async fn prop(ctx: &AppContext, parts: &Parts, principal: &Principal) -> Value {
    let (applied, preview) = for_request(ctx, parts, principal).await;
    let Some(applied) = applied else {
        return built_in();
    };
    let spec = &applied.theme.spec;
    let arrangements: serde_json::Map<String, Value> = PageKind::ALL
        .into_iter()
        .map(|kind| (kind.name().to_owned(), json!(spec.arrangement(kind).name())))
        .collect();
    json!({
        "id": applied.theme.id,
        "version": applied.theme.version,
        "preview": preview,
        "stylesheets": applied.theme.stylesheet_urls(),
        "tokens": applied.tokens_url,
        "account_tokens": applied.account_tokens_url,
        "classes": applied.classes,
        "zones": spec.zones.iter().map(|zone| zone.name()).collect::<Vec<_>>(),
        "arrangements": arrangements,
        "logo": ctx.themes.logo(&ctx.media, &applied.settings).await,
    })
}

/// The `theme` prop of the built-in look.
pub fn built_in() -> Value {
    let arrangements: serde_json::Map<String, Value> = PageKind::ALL
        .into_iter()
        .map(|kind| (kind.name().to_owned(), json!("single")))
        .collect();
    json!({
        "id": null,
        "version": null,
        "preview": false,
        "stylesheets": [],
        "tokens": null,
        "account_tokens": null,
        "classes": [],
        "zones": BUILT_IN_ZONES.iter().map(|zone| zone.name()).collect::<Vec<_>>(),
        "arrangements": arrangements,
        "logo": null,
    })
}

/// Whether the page at `path` shows a theme: every page but the admin's (the live preview
/// of an item, `/admin/content/…/preview`, is a public page).
pub fn themed_path(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or_default();
    let admin = path == "/admin" || path.starts_with("/admin/") || path.starts_with("/plugins/");
    !admin || (path.starts_with("/admin/content/") && path.ends_with("/preview"))
}

/// The stylesheets a full page load links ([`corlith_http::PageStyles`]): the token
/// stylesheet on every themed page — on credential pages the colours-only one (thirteenth
/// review D9) —, the theme's own stylesheets only on pages that take no credentials (never on
/// `Auth/*`, never on the admin).
#[derive(Debug, Default)]
pub struct ThemeStyles;

impl corlith_http::PageStyles for ThemeStyles {
    fn stylesheets(&self, page: &Page) -> Vec<String> {
        let Some(kind) = PageKind::of_component(&page.component) else {
            return Vec::new();
        };
        let Some(theme) = page.props.get("theme") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let tokens = if kind.themed_styles() {
            "tokens"
        } else {
            "account_tokens"
        };
        if let Some(tokens) = theme.get(tokens).and_then(Value::as_str) {
            out.push(tokens.to_owned());
        }
        if kind.themed_styles()
            && let Some(sheets) = theme.get("stylesheets").and_then(Value::as_array)
        {
            out.extend(sheets.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        // The sheets of the page's designs, last: a design wins over the theme.
        if kind.themed_styles()
            && let Some(sheets) = page
                .props
                .get("page_styles")
                .and_then(|styles| styles.get("sheets"))
                .and_then(Value::as_array)
        {
            out.extend(sheets.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        out
    }

    /// The site's icon, on every page (the kernel's shared `site` prop).
    fn icon(&self, page: &Page) -> Option<String> {
        page.props
            .get("site")?
            .get("icon")?
            .as_str()
            .map(str::to_owned)
    }

    fn modules(&self, page: &Page) -> Vec<String> {
        if crate::plugin_public::shows_document(page) {
            vec![crate::plugin_public::DOCUMENT_VIEW.to_owned()]
        } else {
            Vec::new()
        }
    }

    fn structured_data(&self, page: &Page) -> Vec<String> {
        page.props
            .get("layout")
            .and_then(|layout| layout.pointer("/meta/json_ld"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|text| text.as_str().map(str::to_owned))
            .collect()
    }
}

/// The schema of `theme.*` documents (checked on import): `theme.site` names a theme by id;
/// `theme.settings.<id>` has the settings' shape, and fits the theme when it is running.
///
/// It holds the plugins weakly: the configuration store it is registered with is reachable from
/// the plugins (through their host), and a strong reference would keep a dropped application
/// alive.
#[derive(Debug, Clone)]
pub struct DocumentSchema {
    plugins: std::sync::Weak<Plugins>,
}

impl DocumentSchema {
    pub(crate) fn new(plugins: &Arc<Plugins>) -> Self {
        Self {
            plugins: Arc::downgrade(plugins),
        }
    }
}

impl corlith_entity::ConfigSchema for DocumentSchema {
    fn prefix(&self) -> &str {
        DOCUMENT_PREFIX
    }

    /// The placements: the content types of their conditions, the term sets of their terms
    /// pieces and the types of the items their content pieces name by key. A theme's own settings name no subtype.
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        if name != corlith_theme::placements::PLACEMENTS_DOCUMENT {
            return None;
        }
        let mut data = data.clone();
        let mut changed = false;
        for placement in data
            .get_mut("placements")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if rename.entity_type.as_str() == crate::CONTENT
                && let Some(conditions) = placement.get_mut("conditions")
                && let Some(renamed) = rename.in_list_at(conditions, "subtypes")
            {
                *conditions = renamed;
                changed = true;
            }
            if rename.entity_type.as_str() == crate::terms::TERM
                && let Some(piece) = placement.get_mut("piece")
                && piece.get("kind").and_then(Value::as_str) == Some("terms")
                && piece.get("set").and_then(Value::as_str) == Some(rename.from.as_str())
            {
                piece["set"] = Value::String(rename.to.to_string());
                changed = true;
            }
            if rename.entity_type.as_str() == placements::BLOCK
                && let Some(piece) = placement.get_mut("piece")
                && piece.get("kind").and_then(Value::as_str) == Some("content")
                && let Some(renamed) = piece
                    .get("item")
                    .and_then(Value::as_str)
                    .and_then(corlith_core::KeyName::parse)
                    .and_then(|name| name.renamed(&rename.from, &rename.to))
            {
                piece["item"] = Value::String(renamed.to_string());
                changed = true;
            }
        }
        changed.then(|| (name.to_owned(), data))
    }

    /// The placements' headings and the text of text pieces (keyed by placement id). Theme
    /// settings and the site's theme hold no text.
    fn translatable(&self, name: &str, data: &Value) -> Vec<corlith_entity::TranslatableText> {
        use corlith_entity::config_translation::pointer;
        use corlith_theme::placements::{MAX_TEXT_CHARS, MAX_TITLE_CHARS};
        if name != corlith_theme::placements::PLACEMENTS_DOCUMENT {
            return Vec::new();
        }
        let mut members = corlith_entity::Members::new(data);
        for (index, id) in members.named("/placements", "id") {
            let at = index.to_string();
            members.line(
                format!("placements.{id}.title"),
                pointer(&["placements", &at, "title"]),
                MAX_TITLE_CHARS,
            );
            if data.pointer(&pointer(&["placements", &at, "piece", "kind"]))
                == Some(&Value::String("text".to_owned()))
            {
                members.lines(
                    format!("placements.{id}.text"),
                    pointer(&["placements", &at, "piece", "text"]),
                    MAX_TEXT_CHARS,
                );
            }
        }
        members.finish()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if name == corlith_theme::placements::PLACEMENTS_DOCUMENT {
            match serde_json::from_value::<corlith_theme::Placements>(data.clone()) {
                Ok(placements) => return placements.check(),
                Err(error) => {
                    errors.add(
                        "",
                        msg!("kernel-themes-not-placements", error = error.to_string()),
                    );
                    return errors;
                }
            }
        }
        if name == SITE_DOCUMENT {
            match serde_json::from_value::<SiteTheme>(data.clone()) {
                Err(error) => {
                    errors.add(
                        "",
                        msg!("kernel-themes-not-site-theme", error = error.to_string()),
                    );
                }
                // Only a theme running here may be imported as the site's (thirteenth review
                // D17): an id that is not installed yet would go live, unseen, with whatever
                // package is installed under it later.
                Ok(SiteTheme {
                    active: Some(theme),
                }) if self.plugins.upgrade().is_some_and(|plugins| {
                    plugins
                        .manager()
                        .running_manifest(&theme)
                        .and_then(|manifest| manifest.theme)
                        .is_none()
                }) =>
                {
                    errors.add(
                        "active",
                        msg!("kernel-themes-not-running", theme = theme.as_str()),
                    );
                }
                Ok(_) => {}
            }
            return errors;
        }
        let Some(id) = name
            .strip_prefix(corlith_theme::SETTINGS_PREFIX)
            .and_then(|id| Identifier::new(id).ok())
        else {
            errors.add("", msg!("kernel-language-unknown-document"));
            return errors;
        };
        let settings = match serde_json::from_value::<ThemeSettings>(data.clone()) {
            Ok(settings) => settings,
            Err(error) => {
                errors.add(
                    "",
                    msg!("kernel-themes-not-settings", error = error.to_string()),
                );
                return errors;
            }
        };
        if let Some(spec) = self
            .plugins
            .upgrade()
            .and_then(|plugins| plugins.manager().running_manifest(&id))
            .and_then(|manifest| manifest.theme)
        {
            errors.merge_prefixed("", settings.validate(&spec));
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D15 residuals (fourteenth review E12): a read failure is retried after a while, a
    /// compile failure is not; missed token sheets are computed at most once a second.
    #[test]
    fn read_failures_expire_and_token_misses_are_rate_limited() {
        let now = std::time::Instant::now();
        let mut failures = Failures::default();
        failures.remember("read".into(), vec!["gone".into()], Some(now + READ_RETRY));
        failures.remember("compile".into(), vec!["bad".into()], None);
        assert_eq!(failures.known("read", now), Some(vec![Text::from("gone")]));
        assert_eq!(failures.known("read", now + READ_RETRY), None);
        assert_eq!(failures.known("read", now), None, "forgotten once retried");
        let later = now + READ_RETRY * 100;
        assert_eq!(
            failures.known("compile", later),
            Some(vec![Text::from("bad")])
        );

        let mut last = None;
        assert!(may_run(&mut last, now, TOKEN_MISS_INTERVAL));
        assert!(!may_run(&mut last, now, TOKEN_MISS_INTERVAL));
        assert!(!may_run(
            &mut last,
            now + TOKEN_MISS_INTERVAL / 2,
            TOKEN_MISS_INTERVAL
        ));
        assert!(may_run(
            &mut last,
            now + TOKEN_MISS_INTERVAL,
            TOKEN_MISS_INTERVAL
        ));
    }

    /// F15: once the site theme's sheets are computed at an epoch, misses at that epoch cost
    /// nothing; a new epoch or another theme may compute again.
    #[test]
    fn misses_at_an_epoch_already_computed_spend_nothing() {
        let known = Some(("site".to_owned(), 7));
        assert!(known_at(&known, "site", 7));
        assert!(!known_at(&known, "site", 8));
        assert!(!known_at(&known, "other", 7));
        assert!(!known_at(&None, "site", 7));
    }

    #[test]
    fn admin_paths_are_never_themed_but_the_live_preview_is() {
        assert!(themed_path("/"));
        assert!(themed_path("/content/x"));
        assert!(themed_path("/login"));
        assert!(themed_path("/administrators-guide"));
        assert!(!themed_path("/admin"));
        assert!(!themed_path("/admin/themes"));
        assert!(!themed_path("/plugins/x/"));
        assert!(themed_path(
            "/admin/content/content/1/preview?presentation=full"
        ));
        assert!(!themed_path("/admin/content/content/1/edit"));
    }

    #[test]
    fn stylesheets_never_reach_credential_or_admin_pages() {
        let theme = json!({
            "tokens": "/theme-tokens/t/a.css",
            "account_tokens": "/theme-tokens/t/c.css",
            "stylesheets": ["/theme-assets/t/b/x.css"],
        });
        let page = |component: &str| Page {
            component: component.to_owned(),
            props: serde_json::Map::from_iter([
                ("theme".to_owned(), theme.clone()),
                (
                    "page_styles".to_owned(),
                    json!({ "sheets": ["/design-styles/site/d.css"] }),
                ),
            ]),
            url: "/".to_owned(),
            version: String::new(),
            encrypt_history: false,
            clear_history: false,
            preserve_fragment: false,
            deferred_props: BTreeMap::new(),
            merge_props: Vec::new(),
            prepend_props: Vec::new(),
            deep_merge_props: Vec::new(),
            match_props_on: Vec::new(),
            once_props: BTreeMap::new(),
            scroll_props: BTreeMap::new(),
            shared_props: Vec::new(),
            flash: None,
        };
        use corlith_http::PageStyles;
        assert_eq!(
            ThemeStyles.stylesheets(&page("Site/Home")),
            vec![
                "/theme-tokens/t/a.css",
                "/theme-assets/t/b/x.css",
                "/design-styles/site/d.css"
            ],
            "a design's sheets come after the theme's"
        );
        // Credential pages: the colours-only token sheet, never the one with the theme's
        // fonts (thirteenth review D9).
        assert_eq!(
            ThemeStyles.stylesheets(&page("Auth/Login")),
            vec!["/theme-tokens/t/c.css"]
        );
        assert!(ThemeStyles.stylesheets(&page("Admin/Dashboard")).is_empty());
    }

    #[test]
    fn the_default_theme_passes_every_check() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/harbour");
        let package = corlith_plugin::Package::from_dir(&dir).expect("the default theme reads");
        assert!(package.manifest.is_theme());
        check_package(&package).expect("the default theme compiles");
    }

    #[test]
    fn media_checks_refuse_what_uploads_refuse() {
        assert_eq!(
            MediaCheck
                .sniff(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                .as_deref(),
            Some("image/png")
        );
        assert_eq!(MediaCheck.sniff(b"<html><script>alert(1)</script>"), None);
        assert!(
            MediaCheck
                .svg_problem(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>"
                )
                .is_some()
        );
        assert!(MediaCheck
            .svg_problem(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>")
            .is_none());
    }

    #[test]
    fn theme_documents_belong_to_their_permissions() {
        use crate::config_transfer::{Owner, namespace};
        let owner = |name: &str| namespace(name).map(|found| found.owner);
        assert_eq!(
            owner("theme.site"),
            Some(Owner::Permission(THEMES_ADMINISTER))
        );
        assert_eq!(
            owner("theme.settings.harbour"),
            Some(Owner::Permission(THEMES_ADMINISTER))
        );
        assert_eq!(
            owner("theme.placements"),
            Some(Owner::Permission(placements::PLACEMENTS_ADMINISTER))
        );
    }

    #[test]
    fn imported_theme_documents_are_checked() {
        use corlith_entity::ConfigSchema;
        let schema = DocumentSchema {
            plugins: std::sync::Weak::new(),
        };
        let fine = |name: &str, data: Value| schema.validate(name, &data, None).is_empty();
        assert!(fine("theme.site", json!({ "active": "harbour" })));
        assert!(fine("theme.site", json!({ "active": null })));
        assert!(!fine("theme.site", json!({ "active": "Not A Name" })));
        assert!(!fine(
            "theme.site",
            json!({ "active": "harbour", "script": "x" })
        ));
        assert!(fine(
            "theme.settings.harbour",
            json!({ "tokens": { "text": "#000000" } })
        ));
        assert!(!fine("theme.settings.harbour", json!({ "css": "body{}" })));
        assert!(!fine("theme.settings.Bad", json!({})));
        assert!(!fine("theme.unknown", json!({})));
        assert!(fine(
            "theme.placements",
            json!({ "placements": [{ "id": "a", "zone": "footer", "piece": { "kind": "text", "text": "Hi" } }] })
        ));
        assert!(!fine(
            "theme.placements",
            json!({ "placements": [{ "id": "a", "zone": "footer", "piece": { "kind": "html", "html": "<b>" } }] })
        ));
        assert!(!fine(
            "theme.placements",
            json!({ "placements": [{ "id": "a", "zone": "footer", "piece": { "kind": "text", "text": "\u{0007}" } }] })
        ));
    }

    #[test]
    fn the_built_in_look_has_header_navigation_and_footer() {
        let prop = built_in();
        assert_eq!(
            prop["zones"],
            json!([
                "announcement",
                "header",
                "navigation",
                "after_content",
                "footer"
            ])
        );
        assert_eq!(prop["arrangements"]["item"], "single");
        assert_eq!(prop["stylesheets"], json!([]));
    }
}
