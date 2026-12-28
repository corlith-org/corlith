//! `Admin/Plugins/Index` (install, enable with consent, disable, uninstall, switch between
//! installed versions) and the generic plugin route rendering `Admin/Plugins/Page`.

use std::collections::{BTreeSet, HashMap};

use axum::body::Body;
use axum::extract::{FromRequest, Multipart, Path, Request, State};
use axum::http::{HeaderName, HeaderValue};
use axum::response::Response;
use corlith_core::{Error, Identifier, Text, msg};
use corlith_http::session::{self as flash, Flash, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance;
use corlith_kernel::governance::plugins::PROBATION_REASON;
use corlith_kernel::host::{kv_namespace, plugin_principal};
use corlith_kernel::language::RequestLanguage;
use corlith_kernel::plugin_public;
use corlith_kernel::plugins::{
    Integrity, PluginOverview, Recoverable, Removal, RemovalConfirmation, Requirement, TrustState,
    key_fingerprint, parse_version,
};
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
use corlith_plugin::manifest::{Method, Route};
use corlith_plugin::ui::{FormMethod, UiNode};
use corlith_plugin::{
    Audience, Capability, InstalledPlugin, PluginRequest, PluginReview, PluginStatus,
    RecoveryDecision, Weight, is_notable,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::permissions::PLUGIN_ADMINISTER;
use crate::support::{admin, done, parse_name};
use crate::view::rekey;

const INDEX: &str = "/admin/plugins";
/// The themes page: where a theme package's lifecycle actions return.
const THEMES_INDEX: &str = "/admin/themes";

/// The page of the plugin `id`.
fn page_of(id: &Identifier) -> String {
    format!("{INDEX}/{id}")
}

/// Where the actions on a package return: the themes page for a theme, else the plugin's page.
fn index_for(manifest: &corlith_plugin::Manifest) -> String {
    if manifest.is_theme() {
        THEMES_INDEX.to_owned()
    } else {
        page_of(&manifest.id)
    }
}

/// [`index_for`] the installed package `id` (the list when it is not installed).
async fn index_of(ctx: &AppContext, id: &Identifier) -> String {
    match ctx.plugins.list().await {
        Ok(list) => list
            .iter()
            .find(|plugin| &plugin.id == id)
            .map_or_else(|| INDEX.to_owned(), |plugin| index_for(&plugin.manifest)),
        Err(_) => INDEX.to_owned(),
    }
}
/// Multipart field carrying the package.
pub const PACKAGE_FIELD: &str = "package";
/// Room left in the request body limit for the multipart framing around the package.
pub const MULTIPART_OVERHEAD: usize = 16 * 1024;

/// The largest package the upload form accepts (the body limit minus the framing).
pub fn max_upload_bytes(ctx: &AppContext) -> usize {
    ctx.body_limit.saturating_sub(MULTIPART_OVERHEAD)
}

#[derive(Debug, Serialize)]
struct CapabilityView {
    id: String,
    description: String,
    /// Reaches data or systems beyond the plugin's own (flagged on the consent screen).
    sensitive: bool,
    /// Its group on the consent screen: `data`, `reach` or `own`.
    weight: Weight,
    granted: bool,
}

/// The kinds of records a package keeps, counted for the sentence that sums them up.
#[derive(Debug, Serialize)]
struct RecordsView {
    kinds: usize,
    /// All but those the package says are about nobody.
    personal: usize,
}

impl RecordsView {
    fn of(review: &PluginReview) -> Self {
        let (kinds, personal) = review.records;
        Self { kinds, personal }
    }
}

fn notable(review: &PluginReview) -> Vec<String> {
    let notable = review.declarations.iter().filter(|text| is_notable(text));
    notable.map(Text::current).collect()
}

/// A hook as the consent screen shows it.
#[derive(Debug, Serialize)]
struct HookView {
    name: String,
    /// What the plugin sees and can change, or why it is refused.
    description: String,
    /// Whether its reply counts with the requested capabilities (`false`: read only).
    influences: bool,
    /// Why the plugin cannot have this hook (it will not start until resolved).
    problem: Option<String>,
}

#[derive(Debug, Serialize)]
struct PermissionView {
    id: String,
    title: String,
    description: String,
    restricted: bool,
}

#[derive(Debug, Serialize)]
struct DeclaredRouteView {
    method: String,
    /// Under the plugin's mount, e.g. `/plugins/hello/greet`.
    path: String,
    /// Empty for a public route anyone may call.
    permission: String,
    /// `admin`, `public` or `webhook`.
    audience: &'static str,
}

#[derive(Debug, Serialize)]
struct SettingView {
    name: String,
    title: String,
    description: String,
    required: bool,
    set: bool,
    /// [`corlith_kernel::plugins::setting_kind`].
    kind: &'static str,
    /// What a `choice` chooses from.
    options: Vec<String>,
    /// The value the plugin sees (stored, else the default).
    value: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct PublisherChangeView {
    /// Fingerprints (`None`: unsigned).
    previous: Option<String>,
    current: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct StorageView {
    keys: u64,
    bytes: u64,
    max_keys: u64,
    max_bytes: u64,
}

#[derive(Debug, Serialize)]
struct RouteView {
    path: String,
    label: String,
}

#[derive(Debug, Serialize)]
struct VersionView {
    version: String,
    current: bool,
    previous: bool,
    trust: &'static str,
    granted: Vec<String>,
    /// The restrictions activating this version would remove from the running one
    /// (what the plugin manager would stage it for review for): listed with the switch.
    removes: Vec<String>,
}

#[derive(Debug, Serialize)]
struct RequirementView {
    id: String,
    requirement: String,
    installed: Option<String>,
    enabled: bool,
    satisfied: bool,
}

impl From<&Requirement> for RequirementView {
    fn from(requirement: &Requirement) -> Self {
        Self {
            id: requirement.id.to_string(),
            requirement: requirement.requirement.clone(),
            installed: requirement.installed.as_ref().map(ToString::to_string),
            enabled: requirement.enabled,
            satisfied: requirement.satisfied,
        }
    }
}

/// `PluginInfo`.
#[derive(Debug, Serialize)]
pub struct PluginInfo {
    id: String,
    name: String,
    version: String,
    description: String,
    author: String,
    status: &'static str,
    /// Loaded and handling hooks and requests.
    active: bool,
    trust: &'static str,
    integrity: Integrity,
    api_version: String,
    deprecations: Vec<String>,
    capabilities: Vec<CapabilityView>,
    routes: Vec<RouteView>,
    requires: Vec<RequirementView>,
    dependents: Vec<String>,
    versions: Vec<VersionView>,
    /// The manifest's digest, shown for reference.
    manifest_sha256: String,
    /// Consent is bound to this digest (the whole package and its signer): send it back
    /// with the grant.
    consent_sha256: String,
    hooks: Vec<HookView>,
    permissions: Vec<PermissionView>,
    declared_routes: Vec<DeclaredRouteView>,
    /// What it keeps, runs, opens and offers, one sentence each.
    declarations: Vec<String>,
    /// Those of them the consent screen shows without being asked ([`is_notable`]).
    notable_declarations: Vec<String>,
    records: RecordsView,
    settings: Vec<SettingView>,
    publisher_change: Option<PublisherChangeView>,
    /// Components listed by the package's SBOM (`None`: it carries none).
    sbom_components: Option<usize>,
    /// Stopped by the circuit breaker after repeated faults.
    suspended: bool,
    storage: Option<StorageView>,
    /// A version staged for review beside this (running) one.
    candidate: Option<CandidateView>,
    /// It restricts access, listings, saves or deletions (or declares itself so).
    security_critical: bool,
    /// Set while it is meant to be enabled but is held (not running) with its restrictions
    /// still denying in its place: why.
    held: Option<String>,
    /// What disabling or uninstalling it removes, itemised (empty unless security-critical):
    /// the confirmation must send back exactly these as `confirm_restrictions`.
    removal: Vec<String>,
    /// The version `removal` describes: the confirmation is bound to it (a confirmation
    /// given for another version is refused).
    removal_version: String,
    /// The consent digest (contents and signer) of that version, sent back with it.
    removal_consent_sha256: String,
    /// The sentence the confirmation shows.
    disable_warning: Option<String>,
    /// The restrictions enabling this version removes (what its recent versions
    /// restricted and it does not): the consent dialog lists them and sends them back as
    /// `acknowledge_removed`.
    removed_restrictions: Vec<String>,
    /// Earlier versions it can be recovered to, listed only while it is held after a
    /// publisher key revocation.
    recoverable: Vec<RecoverableView>,
}

/// An installed version a held plugin may be recovered to.
#[derive(Debug, Serialize)]
struct RecoverableView {
    version: String,
    /// The digest recorded at install: the decision names it.
    contents_sha256: String,
    /// It is the version that is held now.
    current: bool,
    /// Its own signer is revoked too.
    signer_revoked: bool,
    restrictions: Vec<String>,
    /// What recovering it removes: the decision must list exactly these (`accept_removed`).
    removes: Vec<String>,
}

impl From<&Recoverable> for RecoverableView {
    fn from(version: &Recoverable) -> Self {
        Self {
            version: version.version.to_string(),
            contents_sha256: version.contents_sha256.clone(),
            current: version.current,
            signer_revoked: version.signer_revoked,
            restrictions: version.restrictions.clone(),
            removes: version.removes.clone(),
        }
    }
}

/// A version staged for review beside the running one: the same consent screen as the
/// plugin's own, plus why it needs review. The running version keeps working until it is
/// approved or discarded.
#[derive(Debug, Serialize)]
struct CandidateView {
    id: String,
    name: String,
    description: String,
    author: String,
    version: String,
    trust: &'static str,
    capabilities: Vec<CapabilityView>,
    hooks: Vec<HookView>,
    permissions: Vec<PermissionView>,
    declared_routes: Vec<DeclaredRouteView>,
    /// What it keeps, runs, opens and offers, one sentence each.
    declarations: Vec<String>,
    /// Those of them the consent screen shows without being asked ([`is_notable`]).
    notable_declarations: Vec<String>,
    records: RecordsView,
    /// Settings are reviewed on the running version; required new ones are named in
    /// `reasons`.
    settings: Vec<SettingView>,
    publisher_change: Option<PublisherChangeView>,
    sbom_components: Option<usize>,
    manifest_sha256: String,
    /// What approving it must name.
    consent_sha256: String,
    /// Why it needs review, one sentence each.
    reasons: Vec<String>,
    /// It restricts access, listings, saves or deletions (or declares itself so).
    security_critical: bool,
    /// The restrictions approving it removes from the running version: the dialog lists
    /// them prominently and sends them back as `acknowledge_removed`.
    removed_restrictions: Vec<String>,
    /// Unix-time text (RFC 3339) from which it may activate: it only waits for the site's
    /// minimum release age (`plugins.release_age`).
    soak_until: Option<String>,
    /// Why the system rolled the running version back to the one beside it, when this
    /// candidate is a version that failed its probation.
    rolled_back: Option<String>,
}

pub(crate) fn rfc3339(seconds: u64) -> Option<String> {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn hook_views(review: &PluginReview) -> Vec<HookView> {
    review
        .hooks
        .iter()
        .map(|hook| HookView {
            name: hook.name.clone(),
            description: hook.description.current(),
            influences: hook.influences,
            problem: hook.problem.as_ref().map(corlith_core::Text::current),
        })
        .collect()
}

fn permission_views(review: &PluginReview) -> Vec<PermissionView> {
    review
        .permissions
        .iter()
        .map(|permission| PermissionView {
            id: permission.id.clone(),
            title: permission.title.clone(),
            description: permission.description.clone(),
            restricted: permission.restricted,
        })
        .collect()
}

/// The package's own pages in the administration, by name. A package that names its pages is
/// linked to those (and to its first page); one that names none is linked to all, named after
/// their addresses.
fn page_links(manifest: &corlith_plugin::Manifest) -> Vec<RouteView> {
    let pages = || manifest.routes.iter().filter(|route| route.is_page());
    let named = pages().any(|route| route.title.is_some());
    pages()
        .filter(|route| !named || route.title.is_some() || route.path.is_empty())
        .map(|route| RouteView {
            path: format!("{}{}", manifest.mount(), route.path),
            label: match &route.title {
                Some(title) => title.clone(),
                None if route.path.is_empty() => manifest.name.clone(),
                None => in_words(route),
            },
        })
        .collect()
}

/// `export/open-orders` as "Export open orders".
fn in_words(route: &Route) -> String {
    let words = route.path.replace(['/', '-', '_'], " ");
    let mut chars = words.chars();
    let first = chars.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}

fn declared_route_views(review: &PluginReview, mount: &str) -> Vec<DeclaredRouteView> {
    review
        .routes
        .iter()
        .map(|route| DeclaredRouteView {
            method: route.method.to_string(),
            path: route
                .mount
                .clone()
                .unwrap_or_else(|| format!("{mount}{}", route.path)),
            permission: route.permission.clone(),
            audience: match route.audience {
                _ if route.webhook => "webhook",
                Audience::Admin => "admin",
                Audience::Public => "public",
            },
        })
        .collect()
}

fn publisher_change_view(review: &PluginReview) -> Option<PublisherChangeView> {
    review
        .publisher_change
        .as_ref()
        .map(|change| PublisherChangeView {
            previous: change.previous.as_deref().map(key_fingerprint),
            current: change.current.as_deref().map(key_fingerprint),
        })
}

impl CandidateView {
    fn new(plugin: &InstalledPlugin, review: &PluginReview) -> Self {
        let mount = plugin.manifest.mount();
        Self {
            id: review.id.to_string(),
            name: review.name.clone(),
            description: review.description.clone(),
            author: review.author.clone(),
            version: review.version.to_string(),
            // Staged files were verified when they were staged.
            trust: TrustState::of(&review.verification, Integrity::Intact).as_str(),
            capabilities: review
                .capabilities
                .iter()
                .map(|capability| CapabilityView {
                    id: capability.capability.to_string(),
                    description: capability.description.current(),
                    sensitive: capability.sensitive,
                    weight: capability.weight,
                    granted: plugin.granted.contains(&capability.capability),
                })
                .collect(),
            hooks: hook_views(review),
            permissions: permission_views(review),
            declared_routes: declared_route_views(review, &mount),
            declarations: review.declarations.iter().map(Text::current).collect(),
            notable_declarations: notable(review),
            records: RecordsView::of(review),
            settings: Vec::new(),
            publisher_change: publisher_change_view(review),
            sbom_components: None,
            manifest_sha256: review.manifest_sha256.clone(),
            consent_sha256: review.consent_sha256.clone(),
            reasons: review.reasons.clone(),
            security_critical: review.security_critical,
            removed_restrictions: review.removed_restrictions.clone(),
            soak_until: plugin
                .candidate
                .as_ref()
                .and_then(|candidate| candidate.soak_until)
                .and_then(rfc3339),
            rolled_back: review
                .reasons
                .iter()
                .find(|reason| reason.contains(PROBATION_REASON))
                .cloned(),
        }
    }
}

/// The contract status of a plugin.
fn status(plugin: &InstalledPlugin) -> &'static str {
    match plugin.status {
        PluginStatus::Enabled => "enabled",
        PluginStatus::NeedsReview => "needs_review",
        // Never enabled: nothing granted yet although something is requested, or
        // nothing requested and never started.
        PluginStatus::Disabled if plugin.granted.is_empty() => "installed",
        PluginStatus::Disabled => "disabled",
    }
}

impl PluginInfo {
    /// `config` tells which settings hold secrets: their values are shown as
    /// [`corlith_entity::REDACTED`] (sending it back keeps the stored value).
    pub(crate) fn new(
        overview: &PluginOverview,
        storage: Option<StorageView>,
        config: &corlith_entity::ConfigStore,
        removal: Removal,
        recoverable: &[Recoverable],
    ) -> Self {
        let plugin = &overview.plugin;
        let running: &[String] = overview
            .versions
            .iter()
            .find(|entry| entry.version.current)
            .map_or(&[], |entry| entry.version.restrictions.as_slice());
        let review = &overview.review;
        let manifest = &plugin.manifest;
        let mount = manifest.mount();
        Self {
            id: manifest.id.to_string(),
            name: manifest.name.clone(),
            version: manifest.version.to_string(),
            description: manifest.description.clone(),
            author: manifest.author.clone(),
            status: status(plugin),
            active: plugin.active,
            trust: overview.trust.as_str(),
            integrity: overview.integrity,
            api_version: overview.interface.clone(),
            deprecations: overview.deprecations.clone(),
            capabilities: manifest
                .capabilities
                .iter()
                .map(|capability| CapabilityView {
                    id: capability.to_string(),
                    description: capability.description().current(),
                    sensitive: review
                        .capabilities
                        .iter()
                        .any(|c| &c.capability == capability && c.sensitive),
                    weight: capability.weight(),
                    granted: plugin.granted.contains(capability),
                })
                .collect(),
            routes: page_links(manifest),
            requires: overview
                .requires
                .iter()
                .map(RequirementView::from)
                .collect(),
            dependents: overview
                .dependents
                .iter()
                .map(ToString::to_string)
                .collect(),
            versions: overview
                .versions
                .iter()
                .map(|entry| VersionView {
                    version: entry.version.version.to_string(),
                    current: entry.version.current,
                    previous: entry.version.previous,
                    trust: entry.trust.as_str(),
                    granted: entry
                        .version
                        .granted
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                    removes: if entry.version.current {
                        Vec::new()
                    } else {
                        running
                            .iter()
                            .filter(|name| !entry.version.restrictions.contains(name))
                            .cloned()
                            .collect()
                    },
                })
                .collect(),
            manifest_sha256: review.manifest_sha256.clone(),
            consent_sha256: review.consent_sha256.clone(),
            hooks: hook_views(review),
            permissions: permission_views(review),
            declared_routes: declared_route_views(review, &mount),
            declarations: review.declarations.iter().map(Text::current).collect(),
            notable_declarations: notable(review),
            records: RecordsView::of(review),
            settings: overview
                .settings
                .iter()
                .map(|setting| SettingView {
                    name: setting.name.to_string(),
                    title: setting.title.clone(),
                    description: setting.description.clone(),
                    required: setting.required,
                    set: setting.set,
                    kind: setting.kind,
                    options: setting.options.clone(),
                    value: if setting.set
                        && config.is_secret(&format!("plugin.{}.{}", manifest.id, setting.name))
                    {
                        Some(serde_json::Value::String(
                            corlith_entity::REDACTED.to_owned(),
                        ))
                    } else {
                        setting.value.clone()
                    },
                })
                .collect(),
            publisher_change: publisher_change_view(review),
            sbom_components: overview.sbom_components,
            suspended: plugin.suspended,
            storage,
            candidate: overview
                .candidate_review
                .as_ref()
                .map(|candidate| CandidateView::new(plugin, candidate)),
            security_critical: plugin.security_critical || review.security_critical,
            held: plugin.held.clone(),
            removal: removal.items,
            removal_version: removal.version.to_string(),
            removal_consent_sha256: removal.consent_sha256,
            disable_warning: review.disable_warning.clone(),
            removed_restrictions: review.removed_restrictions.clone(),
            recoverable: recoverable.iter().map(RecoverableView::from).collect(),
        }
    }
}

/// Keys and bytes the plugin's key/value namespace uses, against its quota.
pub(crate) async fn storage(
    ctx: &AppContext,
    id: &Identifier,
) -> Result<Option<StorageView>, Error> {
    let Ok(namespace) = kv_namespace(id) else {
        return Ok(None);
    };
    let usage = ctx.kv.namespace(namespace).usage().await?;
    Ok(Some(StorageView {
        keys: usage.keys,
        bytes: usage.bytes,
        max_keys: ctx.plugins.kv_limits().max_keys,
        max_bytes: ctx.plugins.kv_limits().max_namespace_bytes,
    }))
}

/// Why a plugin waits for somebody; the kinds are the page's to put in words.
#[derive(Debug, Serialize)]
struct NeedView {
    kind: &'static str,
    /// The sentence (`held`), the version (`update`) or a setting's title (`setting`).
    text: Option<String>,
}

/// `PluginRow`: one line of the list. Nothing here reads a package's files.
#[derive(Debug, Serialize)]
struct RowView {
    id: String,
    name: String,
    version: String,
    description: String,
    status: &'static str,
    trust: &'static str,
    /// Its own first page, while it runs.
    home: Option<RouteView>,
    needs: Vec<NeedView>,
    /// Its emblem, if the catalogue has one.
    picture: Option<String>,
}

impl RowView {
    async fn new(ctx: &AppContext, plugin: &InstalledPlugin) -> Result<Self, Error> {
        let need = |kind, text| NeedView { kind, text };
        let enabled = plugin.status == PluginStatus::Enabled;
        let mut needs = Vec::new();
        if let Some(why) = &plugin.held {
            needs.push(need("held", Some(why.clone())));
        } else if plugin.status == PluginStatus::NeedsReview {
            needs.push(need("review", None));
        }
        if let Some(candidate) = &plugin.candidate {
            needs.push(need("update", Some(candidate.version.to_string())));
        }
        if enabled {
            let missing = ctx.plugins.missing_settings(plugin).await?;
            let needs_setting = !missing.is_empty();
            needs.extend(
                missing
                    .into_iter()
                    .map(|title| need("setting", Some(title))),
            );
            if plugin.suspended {
                needs.push(need("suspended", None));
            } else if !plugin.active && plugin.held.is_none() && !needs_setting {
                needs.push(need("not_running", None));
            }
        }
        let manifest = &plugin.manifest;
        let running = enabled && plugin.active;
        Ok(Self {
            id: plugin.id.to_string(),
            name: manifest.name.clone(),
            version: plugin.version.to_string(),
            description: manifest.description.clone(),
            status: status(plugin),
            // Whether the files are still what was signed is told after the page
            // (`modified`): that reads them all.
            trust: TrustState::of(&plugin.verification, Integrity::Intact).as_str(),
            home: running.then(|| page_links(manifest)).and_then(|links| {
                let own = manifest.mount();
                let first = links.iter().position(|link| link.path == own).unwrap_or(0);
                links.into_iter().nth(first)
            }),
            needs,
            picture: None,
        })
    }
}

/// `GET /admin/plugins`: the list, those that wait for somebody first.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let mut plugins = Vec::new();
    let catalogue = corlith_kernel::browse::shelf(&ctx).await?.catalogue;
    // Theme packages are listed on the themes page (`crate::themes`).
    for plugin in ctx.plugins.list().await? {
        if !plugin.manifest.is_theme() {
            let mut row = RowView::new(&ctx, &plugin).await?;
            row.picture = catalogue
                .as_ref()
                .and_then(|catalogue| catalogue.find(&plugin.id))
                .and_then(crate::browse::emblem_url);
            plugins.push(row);
        }
    }
    plugins.sort_by_key(|row| (row.needs.is_empty(), row.name.to_lowercase()));
    let keys = governance::publisher_keys(&ctx).await?;
    let checked = ctx.clone();
    inertia
        .render(
            "Admin/Plugins/Index",
            Props::new()
                .value("plugins", plugins)
                .deferred("modified", "files", move || async move {
                    checked.plugins.modified().await
                })
                .value("allow_unsigned", ctx.settings.plugins.allow_unsigned)
                .value("max_upload_bytes", max_upload_bytes(&ctx))
                .value("publisher_keys", keys)
                .value("plugin_news", crate::browse::news(&ctx, &principal).await?)
                .value("browse", ctx.settings.plugins.catalogue.enabled)
                .value("ledger_authenticated", ctx.plugins.ledger_authenticated())
                // Tampered with, or its key is gone: shown loudly.
                .value("ledger_problem", ctx.plugins.ledger_problem())
                .value("ledger_key", crate::browse::ledger_key(&ctx))
                // A configured key waits for `corlith plugin ledger-adopt` (sixth review W3).
                .value(
                    "ledger_adoption_pending",
                    ctx.warnings
                        .has(corlith_kernel::warnings::LEDGER_ADOPTION_PENDING),
                ),
        )
        .await
}

/// `GET /admin/plugins/{id}`: everything about one plugin, and what can be done with it. A
/// theme has its place on the themes page.
pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let id = parse_name(&id).map_err(|_| Error::not_found("plugin"))?;
    let overview = ctx
        .plugins
        .overview_one(&id)
        .await?
        .filter(|overview| !overview.plugin.manifest.is_theme())
        .ok_or_else(|| Error::not_found("plugin"))?;
    let granted = &overview.plugin.granted;
    let mut props = Props::new();
    let writes = |capability: &Capability| matches!(capability, Capability::EntityWrite(_));
    if granted.iter().any(writes) {
        // The format of the text it writes (`null`: the default).
        let chosen = corlith_kernel::plugin_content::chosen_format(&ctx, &id).await?;
        props = props
            .value("chosen_format", chosen)
            .value("text_formats", ctx.text.choices(&principal).await?);
    }
    if granted.contains(&Capability::Connections) {
        let declared = &overview.plugin.manifest.connections;
        let shown = corlith_kernel::plugin_outside::connections::shown(&ctx, &id, declared).await?;
        props = props.value("connections", shown);
    }
    let storage = storage(&ctx, &id).await?;
    let removal = ctx.plugins.removal(&id).await?;
    let recoverable = ctx.plugins.recoverable(&id).await?;
    let info = PluginInfo::new(&overview, storage, &ctx.config, removal, &recoverable);
    inertia
        .render("Admin/Plugins/Show", props.value("plugin", info))
        .await
}

/// A problem with the uploaded package, shown on the `package` field.
fn package_error(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid(PACKAGE_FIELD, message)
}

pub async fn install(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    request: Request,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    // Read only after the gate (an extractor would run before it).
    let mut multipart = Multipart::from_request(request, &())
        .await
        .map_err(|error| package_error(error.body_text()))?;
    let mut package = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| package_error(error.body_text()))?
    {
        if field.name() == Some(PACKAGE_FIELD) {
            package = Some(
                field
                    .bytes()
                    .await
                    .map_err(|error| package_error(error.body_text()))?,
            );
        }
    }
    let package = package.ok_or_else(|| package_error(msg!("admin-plugins-choose-package")))?;
    let installed = governance::plugins::install(&ctx, &principal.actor(), &package)
        .await
        .map_err(|error| match error {
            // The step-up the change needs is asked for by the admin's dialog, not shown on
            // the package.
            Error::Validation(errors) if !errors.get(governance::STEP_UP_FIELD).is_empty() => {
                Error::Validation(errors)
            }
            Error::Validation(errors) => {
                let messages: Vec<String> = errors
                    .iter()
                    .flat_map(|(field, messages)| {
                        messages.iter().map(move |m| format!("{field}: {m}"))
                    })
                    .collect();
                package_error(messages.join("; "))
            }
            error if error.is_public() => package_error(error.to_string()),
            error => error,
        })?;
    if installed.staged {
        // Staged beside the running version, which keeps running until it is approved.
        flash::flash(
            &session,
            Flash::warning(msg!(
                "admin-plugins-needs-review",
                name = &installed.manifest.name,
                version = installed.version.to_string()
            )),
        )
        .await?;
        return Ok(inertia.redirect(&index_for(&installed.manifest)));
    }
    done(
        &inertia,
        &session,
        msg!(
            "admin-plugins-installed",
            name = &installed.manifest.name,
            version = installed.version.to_string()
        ),
        &index_for(&installed.manifest),
    )
    .await
}

/// The capabilities a form grants, parsed (errors keyed `capabilities`).
fn granted(capabilities: &[String]) -> Result<BTreeSet<Capability>, Error> {
    capabilities
        .iter()
        .map(|capability| {
            capability.parse().map_err(|_| {
                Error::invalid(
                    "capabilities",
                    msg!("admin-plugins-unknown-capability", capability = capability),
                )
            })
        })
        .collect()
}

/// `{ version, capabilities, consent_sha256 }`: approve the staged candidate `version`.
#[derive(Debug, Deserialize)]
pub struct ApproveInput {
    #[serde(default)]
    version: String,
    /// The administrator's current password (step-up).
    #[serde(default)]
    password: String,
    #[serde(default)]
    capabilities: Vec<String>,
    /// The candidate's `consent_sha256` the administrator reviewed.
    #[serde(default)]
    consent_sha256: String,
    /// The restrictions the candidate removes from the running version
    /// (`removed_restrictions` of its review), each acknowledged.
    #[serde(default)]
    acknowledge_removed: Vec<String>,
}

/// Approve the version staged beside the running one: it replaces it (or, if it cannot
/// start, the running version keeps running and the candidate stays staged).
pub async fn approve(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: ApproveInput = input.parse()?;
    let id = parse_name(&id)?;
    let version = parse_version(&input.version)?;
    let granted = granted(&input.capabilities)?;
    let plugin = governance::plugins::approve(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &id,
        &version,
        granted,
        &input.consent_sha256,
        &input.acknowledge_removed,
    )
    .await
    .map_err(|error| match error {
        Error::NotFound(message) => Error::invalid("version", message),
        error => refused(rekey(error, keep_password)),
    })?;
    done(
        &inertia,
        &session,
        msg!(
            "admin-plugins-active-notice",
            name = &plugin.manifest.name,
            version = plugin.version.to_string()
        ),
        &index_for(&plugin.manifest),
    )
    .await
}

/// Discard the version staged beside the running one.
pub async fn reject(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let id = parse_name(&id)?;
    let back = index_of(&ctx, &id).await;
    governance::plugins::reject(&ctx, &principal.actor(), &id)
        .await
        .map_err(|error| match error {
            Error::NotFound(message) => Error::invalid("plugin", message),
            error => refused(error),
        })?;
    done(
        &inertia,
        &session,
        msg!("admin-plugins-update-discarded", id = id.as_str()),
        &back,
    )
    .await
}

/// `{ capabilities, consent_sha256 }`: the capabilities the administrator grants, bound
/// to what they reviewed.
#[derive(Debug, Deserialize)]
pub struct EnableInput {
    #[serde(default)]
    capabilities: Vec<String>,
    /// The administrator's current password (step-up).
    #[serde(default)]
    password: String,
    /// The `consent_sha256` of what the administrator reviewed (the whole package and its
    /// signer).
    #[serde(default)]
    consent_sha256: String,
    /// The restrictions enabling it removes (`removed_restrictions`), each acknowledged.
    #[serde(default)]
    acknowledge_removed: Vec<String>,
}

pub async fn enable(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: EnableInput = input.parse()?;
    let id = parse_name(&id)?;
    let back = index_of(&ctx, &id).await;
    let name = plugin_name(&ctx, &id).await?;
    let granted = granted(&input.capabilities)?;
    governance::plugins::enable(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &id,
        granted,
        &input.consent_sha256,
        &input.acknowledge_removed,
    )
    .await
    .map_err(|error| refused(rekey(error, keep_password)))?;
    done(
        &inertia,
        &session,
        msg!("admin-plugins-enabled", name = name),
        &back,
    )
    .await
}

/// `{ confirm_version, confirm_consent_sha256, confirm_restrictions, password }`: for a
/// security-critical plugin, the confirmation of what disabling or uninstalling it removes:
/// its `removal_version` and `removal_consent_sha256`, and exactly its `removal` list, each
/// item confirmed. A confirmation given for another version than the one installed now is
/// refused.
#[derive(Debug, Default, Deserialize)]
pub struct RemovalInput {
    #[serde(default)]
    confirm_version: String,
    #[serde(default)]
    confirm_consent_sha256: String,
    #[serde(default)]
    confirm_restrictions: Vec<String>,
    /// The administrator's current password: needed (step-up) to remove a security-critical
    /// plugin's restrictions, and only for such a plugin.
    #[serde(default)]
    password: String,
}

impl RemovalInput {
    /// The confirmation, when any part of one was sent (a missing version is reported on
    /// `confirm_version`; whether one is needed at all is the gate's decision).
    fn confirmation(&self) -> Result<Option<RemovalConfirmation>, Error> {
        if self.confirm_version.trim().is_empty()
            && self.confirm_consent_sha256.trim().is_empty()
            && self.confirm_restrictions.is_empty()
        {
            return Ok(None);
        }
        let version = semver::Version::parse(self.confirm_version.trim()).map_err(|_| {
            Error::invalid("confirm_version", msg!("admin-plugins-confirm-version"))
        })?;
        Ok(Some(RemovalConfirmation {
            version,
            consent_sha256: self.confirm_consent_sha256.trim().to_owned(),
            restrictions: self.confirm_restrictions.clone(),
        }))
    }
}

pub async fn disable(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: RemovalInput = input.parse_or_default()?;
    let id = parse_name(&id)?;
    let back = index_of(&ctx, &id).await;
    let name = plugin_name(&ctx, &id).await?;
    let confirmation = input.confirmation()?;
    governance::plugins::disable(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &id,
        confirmation.as_ref(),
    )
    .await
    .map_err(refused)?;
    done(
        &inertia,
        &session,
        msg!("admin-plugins-disabled", name = name),
        &back,
    )
    .await
}

pub async fn uninstall(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: RemovalInput = input.parse_or_default()?;
    let id = parse_name(&id)?;
    // The plugin has no page any more.
    let back = match index_of(&ctx, &id).await {
        themes if themes == THEMES_INDEX => themes,
        _ => INDEX.to_owned(),
    };
    let confirmation = input.confirmation()?;
    governance::plugins::uninstall(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &id,
        confirmation.as_ref(),
    )
    .await
    .map_err(refused)?;
    done(
        &inertia,
        &session,
        msg!("admin-plugins-uninstalled", id = id.as_str()),
        &back,
    )
    .await
}

/// `{ key, reason, password }`: revoke a publisher key (administrators only, with their
/// password re-entered; see `corlith_kernel::governance::revoke_publisher_key`).
#[derive(Debug, Deserialize)]
pub struct RevokeKeyInput {
    #[serde(default)]
    key: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    password: String,
}

pub async fn revoke_key(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    if !principal.is_admin {
        return Err(Error::access_denied(governance::REVOKE_KEY_ADMIN_ONLY).into());
    }
    let input: RevokeKeyInput = input.parse()?;
    let stopped = governance::revoke_publisher_key(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &input.key,
        &input.reason,
    )
    .await?;
    let message = if stopped.is_empty() {
        msg!(
            "admin-plugins-key-revoked-notice",
            fingerprint = key_fingerprint(input.key.trim())
        )
    } else {
        msg!(
            "admin-plugins-key-revoked-stopped",
            fingerprint = key_fingerprint(input.key.trim()),
            stopped = stopped
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    done(&inertia, &session, message, INDEX).await
}

/// `{ version, contents_sha256, accept_removed, reason, password }`: run an earlier version
/// of a held plugin again despite its revoked signer (administrators only, with their
/// password re-entered). `contents_sha256` is the digest listed with the version and
/// `accept_removed` exactly the restrictions listed as removed by it.
#[derive(Debug, Deserialize)]
pub struct RecoverInput {
    #[serde(default)]
    version: String,
    #[serde(default)]
    contents_sha256: String,
    #[serde(default)]
    accept_removed: Vec<String>,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    password: String,
}

pub async fn recover(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    if !principal.is_admin {
        return Err(Error::access_denied(governance::plugins::RECOVER_ADMIN_ONLY).into());
    }
    let input: RecoverInput = input.parse()?;
    let id = parse_name(&id)?;
    let version = parse_version(&input.version)?;
    let record = governance::plugins::recover_version(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &id,
        &RecoveryDecision {
            version,
            contents_sha256: input.contents_sha256.trim().to_owned(),
            accept_removed: input.accept_removed,
            reason: input.reason,
        },
    )
    .await
    .map_err(|error| match error {
        Error::NotFound(message) => Error::invalid("version", message),
        error => refused(error),
    })?;
    done(
        &inertia,
        &session,
        match record.signer.as_deref() {
            Some(signer) => msg!(
                "admin-plugins-recovered",
                id = id.as_str(),
                version = record.version.to_string(),
                signer = key_fingerprint(signer)
            ),
            None => msg!(
                "admin-plugins-recovered-unsigned",
                id = id.as_str(),
                version = record.version.to_string()
            ),
        },
        &index_of(&ctx, &id).await,
    )
    .await
}

/// `{ settings: { <key>: value } }`: the plugin's settings to store (`null` reverts one to
/// its default).
#[derive(Debug, Deserialize)]
pub struct SettingsInput {
    #[serde(default)]
    settings: std::collections::BTreeMap<String, serde_json::Value>,
    /// The administrator's current password: needed (step-up) to change the settings of a
    /// security-critical plugin, and only for such a plugin.
    #[serde(default)]
    password: String,
}

/// Save a plugin's settings, each checked against its manifest; errors are keyed
/// `settings.<key>`.
pub async fn save_settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: SettingsInput = input.parse()?;
    let id = parse_name(&id)?;
    governance::plugins::save_settings(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        &id,
        &input.settings,
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-plugins-settings-saved", id = id.as_str()),
        &index_of(&ctx, &id).await,
    )
    .await
}

/// Errors of a consent (enable, approve) are shown on the dialog's `capabilities`
/// field, except the step-up's, which stay on `password`, and the acknowledgement of the
/// restrictions it removes, which stays on `acknowledge_removed`.
fn keep_password(field: &str, message: &str) -> (String, String) {
    let field = if field == governance::plugins::PASSWORD_FIELD
        || field == governance::plugins::ACKNOWLEDGE_FIELD
        || field == governance::STEP_UP_FIELD
    {
        field
    } else {
        "capabilities"
    };
    (field.to_owned(), message.to_owned())
}

/// A refused lifecycle change (enabled dependents, unmet dependencies, a version that is
/// not installed) shown on the `plugin` field, so the page explains it in place.
fn refused(error: Error) -> Error {
    match error {
        Error::Conflict(message) if message != corlith_kernel::plugins::STALE_STATE => {
            Error::invalid("plugin", message)
        }
        error => error,
    }
}

/// `{ version }`: the installed version to activate.
#[derive(Debug, Deserialize)]
pub struct ActivateInput {
    #[serde(default)]
    version: String,
}

/// Switch to another installed version; one that needs review is left for the consent
/// dialog (the same as an upgrade asking for more).
pub async fn activate(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: ActivateInput = input.parse()?;
    let id = parse_name(&id)?;
    let version = parse_version(&input.version)?;
    let plugin = governance::plugins::activate(&ctx, &principal.actor(), &id, &version)
        .await
        .map_err(|error| match error {
            Error::NotFound(message) => Error::invalid("version", message),
            error => refused(error),
        })?;
    switched(&session, &inertia, &plugin).await
}

/// Return to the previously active version.
pub async fn rollback(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let id = parse_name(&id)?;
    let plugin = governance::plugins::rollback(&ctx, &principal.actor(), &id)
        .await
        .map_err(|error| refused(rekey(error, keep_password)))?;
    switched(&session, &inertia, &plugin).await
}

async fn switched(
    session: &Session,
    inertia: &Inertia,
    plugin: &InstalledPlugin,
) -> Result<Response, HttpError> {
    let name = &plugin.manifest.name;
    let message = if plugin.staged {
        Flash::warning(msg!(
            "admin-plugins-needs-review",
            name = name,
            version = plugin.version.to_string()
        ))
    } else if plugin.status == PluginStatus::NeedsReview {
        Flash::warning(msg!(
            "admin-plugins-active-needs-review",
            name = name,
            version = plugin.version.to_string()
        ))
    } else {
        Flash::success(msg!(
            "admin-plugins-active-notice",
            name = name,
            version = plugin.version.to_string()
        ))
    };
    flash::flash(session, message).await?;
    Ok(inertia.redirect(&index_for(&plugin.manifest)))
}

/// `/plugins/{id}` â `/plugins/{id}/` (the mount itself ends with a slash).
pub async fn mount_redirect(
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let id = parse_name(&id)?;
    Ok(inertia.redirect(&format!("/plugins/{id}/")))
}

/// Any method on `/plugins/{id}/{*path}`: permission from the manifest route, then the body
/// ([`plugin_public::bodies`]), then the sandbox. A UI document renders `Admin/Plugins/Page`;
/// other content is returned as is (with the plugin crate's filtered, hardened headers).
pub async fn route(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(params): Path<HashMap<String, String>>,
    language: RequestLanguage,
    inertia: Inertia,
    incoming: Request,
) -> Result<Response, HttpError> {
    let id = parse_name(params.get("id").map(String::as_str).unwrap_or_default())?;
    let path = params.get("path").cloned().unwrap_or_default();
    let mut incoming = incoming.into_body();
    let parts = inertia.parts();
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect();
    let mut request = PluginRequest {
        method: parts.method.as_str().to_owned(),
        path,
        query: parts.uri.query().unwrap_or_default().to_owned(),
        headers,
        body: Vec::new(),
        principal: plugin_principal(&ctx.permissions, &principal),
        mount: None,
        language: language.code.clone(),
        drawn: None,
    };
    let shown_in = language.code;
    let public = plugin_public::respond(&ctx, &id, &request, &inertia, &mut incoming).await?;
    if let Some(response) = public {
        return Ok(response);
    }
    let _held = match plugin_public::read(&ctx, &id, &mut request, &inertia, incoming).await? {
        Ok(held) => held,
        Err(refused) => return Ok(refused),
    };
    if let Some(question) = plugin_public::hold(&ctx, &id, &mut request).await? {
        let name = plugin_name(&ctx, &id).await?;
        let props = Props::new()
            .value("plugin", json!({ "id": id, "name": name }))
            .value("document", question);
        return inertia.render("Admin/Plugins/Page", props).await;
    }
    let response = match ctx.plugins.handle_request(&id, request).await {
        Ok(response) => response,
        Err(error) => return Ok(plugin_public::try_again(&id, &inertia, error)?),
    };
    if let Some(location) = &response.location {
        return Ok(inertia.location(location));
    }
    if response.ui.is_none()
        && inertia.is_inertia()
        && inertia.parts().method == axum::http::Method::GET
    {
        return Ok(plugin_public::alone(&inertia));
    }
    if let Some(reply) = response.typed {
        return Ok(plugin_public::write(&ctx, &principal, &id, reply).await?);
    }
    if let Some(document) = &response.ui {
        let mut ready = plugin_public::documents::prepare(
            &ctx,
            &id,
            principal.user_id(),
            document,
            plugin_public::documents::Shown::InAdministration,
        )
        .await?;
        let place = corlith_theme::placements::PageContext {
            path: "/admin/plugins",
            kind: corlith_theme::PageKind::Item,
            subtype: None,
            language: &shown_in,
            shows: None,
        };
        plugin_public::pieces::place(&ctx, &id, &principal, &place, document, &mut ready).await?;
        let name = plugin_name(&ctx, &id).await?;
        let inertia = if posts(&document.body) {
            inertia
        } else {
            inertia.without_forms()
        };
        let mut page = inertia
            .render(
                "Admin/Plugins/Page",
                Props::new()
                    .value("plugin", json!({ "id": id, "name": name }))
                    .value("document", ready),
            )
            .await?;
        corlith_http::inertia::set_page_status(
            &mut page,
            plugin_public::document_status(response.status),
        );
        return Ok(page);
    }
    Ok(plugin_public::raw(response))
}

/// Whether a plugin's page holds anything that posts (a form, or an action of a table's rows),
/// for which a visitor needs a CSRF token. No kind is left to a wildcard: a new one that posts
/// must be placed here, or its visitors would be refused.
fn posts(nodes: &[UiNode]) -> bool {
    nodes.iter().any(|node| match node {
        UiNode::Form(form) => form.method != FormMethod::Get,
        UiNode::Table { actions, bulk, .. } => {
            bulk.is_some() || actions.iter().any(|row| !row.is_empty())
        }
        UiNode::Section { children, .. }
        | UiNode::Popup { children, .. }
        | UiNode::Bar { children, .. }
        | UiNode::Region { children, .. }
        | UiNode::Updates { children, .. }
        | UiNode::Answer { children, .. } => posts(children),
        UiNode::Floating(floating) => posts(&floating.children),
        UiNode::Thread(thread) => thread.entries.iter().any(|entry| entry.any(&posts)),
        UiNode::Slides(slides) => {
            let mut layers = slides.slides.iter().flat_map(|slide| &slide.layers);
            layers.any(|layer| posts(&layer.children))
        }
        UiNode::Grid(_) => true,
        UiNode::Schedule(schedule) => schedule.moves.is_some(),
        UiNode::Columns { columns } => columns.iter().any(|column| posts(column)),
        UiNode::Tabs { tabs: panels }
        | UiNode::Accordion { items: panels }
        | UiNode::Steps { steps: panels } => panels.iter().any(|panel| posts(&panel.children)),
        UiNode::Heading { .. }
        | UiNode::Text { .. }
        | UiNode::KeyValue { .. }
        | UiNode::Notice { .. }
        | UiNode::Link { .. }
        | UiNode::Image(_)
        | UiNode::Icon(_)
        | UiNode::Person(_)
        | UiNode::Links(_)
        | UiNode::Quote(_)
        | UiNode::Gallery { .. }
        | UiNode::RichText { .. }
        | UiNode::Button { .. }
        | UiNode::Badge { .. }
        | UiNode::Rating { .. }
        | UiNode::Progress { .. }
        | UiNode::Chart { .. }
        | UiNode::List { .. }
        | UiNode::Calendar { .. }
        | UiNode::MapLink { .. }
        | UiNode::Empty { .. }
        | UiNode::Pagination { .. }
        | UiNode::Video { .. }
        | UiNode::Countdown { .. }
        | UiNode::Copy { .. }
        | UiNode::Pdf(_)
        | UiNode::Audio(_)
        | UiNode::Compare(_)
        | UiNode::Map(_)
        | UiNode::Pictures(_)
        // What the other package shows has a token of its own when the host draws it.
        | UiNode::Piece { .. } => false,
    })
}

/// `GET /plugin-assets/{id}/{version}/{*path}`: a file from the active version's
/// `assets/`, with the hardening headers the plugin crate sets. Assets are part of the
/// plugin's pages, so they need the same access: a permission of one of its `GET` routes
/// (a plugin without pages has no visitors for its assets). Responses are `private`:
/// a shared cache must never hand gated files to someone else.
pub async fn asset(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, version, path)): Path<(String, String, String)>,
) -> Result<Response, HttpError> {
    let not_found = || Error::not_found("asset");
    let id = parse_name(&id)?;
    let version = parse_version(&version).map_err(|_| not_found())?;
    let plugin = ctx
        .plugins
        .list()
        .await?
        .into_iter()
        .find(|plugin| plugin.id == id && plugin.active)
        .ok_or_else(not_found)?;
    let permissions: Vec<&str> = plugin
        .manifest
        .routes
        .iter()
        .filter(|route| route.method == Method::Get)
        .map(|route| route.permission.as_str())
        .collect();
    if !principal.can_any(permissions.iter().copied()) {
        return Err(if principal.is_authenticated() {
            Error::access_denied(Text::from(msg!("admin-plugins-files-forbidden")).current())
        } else {
            Error::Unauthenticated
        }
        .into());
    }
    let asset = ctx.plugins.asset(&id, &version, &path).await?;
    let mut response = Response::new(Body::from(asset.body));
    for (name, value) in asset.headers {
        let value = if name.eq_ignore_ascii_case("cache-control") {
            "private, max-age=31536000, immutable".to_owned()
        } else {
            value
        };
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::from_str(&value)) {
            response.headers_mut().insert(name, value);
        }
    }
    Ok(response)
}

async fn plugin_name(ctx: &AppContext, id: &Identifier) -> Result<String, HttpError> {
    Ok(ctx
        .plugins
        .list()
        .await?
        .into_iter()
        .find(|plugin| &plugin.id == id)
        .map(|plugin| plugin.manifest.name)
        .unwrap_or_else(|| id.to_string()))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use corlith_kernel::plugin_public::document_status;
    use corlith_kernel::plugin_public::documents::Shown;
    use corlith_kernel::plugin_public::secrets::{
        WITHHELD, is_sensitive_field, normalize_label, withhold_forms,
    };

    use super::*;

    #[test]
    fn a_page_that_posts_anywhere_gives_its_visitor_a_token() {
        let page = |body: serde_json::Value| -> Vec<UiNode> {
            serde_json::from_value(body).expect("a valid body")
        };
        let form =
            json!({ "type": "form", "action": "save", "fields": [], "submit_label": "Save" });
        let panel = json!([{ "title": "One", "children": [form.clone()] }]);
        let act = json!([[{ "label": "Delete", "action": "delete/1" }]]);
        for body in [
            json!([form.clone()]),
            json!([{ "type": "section", "children": [form.clone()] }]),
            json!([{ "type": "floating", "corner": "top_left", "children": [form.clone()] }]),
            json!([{ "type": "slides", "label": "x", "slides": [
                { "layers": [{ "place": "top", "children": [form.clone()] }] }] }]),
            json!([{ "type": "updates", "region": "x", "children": [form.clone()] }]),
            json!([{ "type": "thread", "entries": [{ "answers": [{ "actions": [form.clone()] }] }] }]),
            json!([{ "type": "grid", "action": "save", "submit_label": "Save", "columns": [], "rows": [] }]),
            json!([{ "type": "schedule", "view": "day", "from": "2027-01-01", "entries": [], "moves": "move" }]),
            json!([{ "type": "columns", "columns": [[], [form.clone()]] }]),
            json!([{ "type": "tabs", "tabs": panel.clone() }]),
            json!([{ "type": "accordion", "items": panel.clone() }]),
            json!([{ "type": "steps", "steps": panel }]),
            json!([{ "type": "bar", "id": "b", "children": [form] }]),
            json!([{ "type": "table", "columns": ["A"], "rows": [["1"]], "actions": act }]),
            json!([{ "type": "table", "columns": ["A"], "rows": [["1"]],
                     "bulk": { "field": "id", "ids": ["1"], "actions": [] } }]),
        ] {
            assert!(posts(&page(body.clone())), "{body}");
        }
        let search = json!({ "type": "form", "action": "", "method": "GET", "fields": [], "submit_label": "Find" });
        assert!(!posts(&page(json!([
            search,
            { "type": "text", "text": "Hello" },
            { "type": "table", "columns": ["A"], "rows": [["1"]] },
        ]))));
    }

    #[test]
    fn a_documents_status_is_kept_unless_it_cannot_describe_a_page() {
        for kept in [200, 201, 404, 409, 422, 500, 503] {
            assert_eq!(document_status(kept).as_u16(), kept);
        }
        for replaced in [0, 99, 101, 301, 302, 304, 999] {
            assert_eq!(document_status(replaced), StatusCode::OK, "{replaced}");
        }
    }

    /// Only a page with a form that posts, at any depth, starts a session.
    #[test]
    fn a_form_that_posts_is_found_at_any_depth() {
        let posts_in = |body: serde_json::Value| {
            let document: corlith_plugin::UiDocument =
                serde_json::from_value(json!({ "version": 1, "title": "t", "body": body }))
                    .expect("a document");
            posts(&document.body)
        };
        let form = |method: Option<&str>| {
            let mut form =
                json!({ "type": "form", "action": "x", "submit_label": "Go", "fields": [] });
            if let Some(method) = method {
                form["method"] = json!(method);
            }
            form
        };
        let section =
            |children: serde_json::Value| json!({ "type": "section", "children": children });
        let text = json!({ "type": "text", "text": "form" });
        assert!(!posts_in(json!([])));
        assert!(!posts_in(json!([text, section(json!([text]))])));
        assert!(!posts_in(json!([form(Some("GET"))])));
        assert!(posts_in(json!([form(None)])), "a form posts by default");
        assert!(posts_in(json!([text, form(Some("POST"))])));
        assert!(posts_in(json!([section(json!([
            text,
            section(json!([form(Some("GET")), form(Some("POST"))]))
        ]))])));
    }

    /// Second review L1: labels in other languages, with invisible characters or in
    /// compatibility forms are read as what they display.
    #[test]
    fn l1_disguised_secret_labels_are_recognised() {
        for label in [
            "Passwort",
            "Kennwort",
            "pa\u{200B}ssword",
            "pass\u{00AD}word",
            "\u{FF30}\u{FF21}\u{FF33}\u{FF33}\u{FF37}\u{FF2F}\u{FF32}\u{FF24}",
            "Mot de passe",
            "Contrase\u{00F1}a",
            "\u{043F}\u{0430}\u{0440}\u{043E}\u{043B}\u{044C}",
        ] {
            assert!(is_sensitive_field("field", label), "{label}");
        }
        assert!(is_sensitive_field("pass\u{200D}word", "x"));
        assert_eq!(normalize_label("A\u{2060}B"), "ab");
    }

    /// Whether `document` is shown as it is; otherwise only its form is missing.
    fn shown(document: &serde_json::Value) -> bool {
        shown_in(document, Shown::ToVisitors)
    }

    fn shown_in(document: &serde_json::Value, place: Shown) -> bool {
        let mut ready = document.clone();
        let id = Identifier::new("hello").expect("id");
        withhold_forms(&id, &mut ready, place).expect("the page is shown");
        assert_eq!(ready["title"], document["title"]);
        let same = ready == *document;
        assert_eq!(ready.to_string().contains(WITHHELD), !same, "{ready}");
        assert!(
            same || !ready.to_string().contains("submit_label"),
            "{ready}"
        );
        same
    }

    #[test]
    fn forms_asking_for_secrets_are_not_shown() {
        for (name, label) in [
            ("password", "Your password"),
            ("new_password", "New"),
            ("pwd", "x"),
            ("api_key", "Key"),
            ("user_token", "Token"),
            ("x", "Password"),
            ("code", "One-time PIN"),
            ("card", "Card number"),
            ("q", "Enter your passphrase"),
            ("x", "Your card number"),
            ("x", "Your passwords"),
            ("x", "Both PINs"),
            ("x", "Your credit card"),
            ("x", "Session ID"),
            ("x", "The key of your session"),
            ("x", "Session code"),
            ("x", "Your login session"),
            ("x", "Sign-in session"),
            ("x", "Log-in of the session"),
            ("x", "Session of your log-in"),
            ("session_id", "x"),
            ("x", "Credit card number, please"),
            ("credit_card_number", "x"),
            ("x", "Security code"),
            ("x", "Passcode"),
            ("x", "CVV2"),
            ("password1", "x"),
            ("x", "pass\u{FE0F}word"),
            ("x", "p\u{E0061}in"),
        ] {
            assert!(is_sensitive_field(name, label), "{name} / {label}");
        }
        for (name, label) in [
            ("name", "Who should we greet?"),
            ("session", "Which session do you want to attend?"),
            ("session", "Sessions"),
            ("session", "Session you want to join, by its key"),
            ("title", "Title"),
            ("count", "How many?"),
            ("email", "Email"),
        ] {
            assert!(!is_sensitive_field(name, label), "{name} / {label}");
        }
        let form = |name: &str, label: &str| {
            json!({ "version": 1, "title": "t", "body": [
                { "type": "section", "children": [
                    { "type": "form", "action": "x", "submit_label": "Go", "fields": [
                        { "name": "name", "label": "Name", "input": { "kind": "text" } },
                        { "name": name, "label": label, "input": { "kind": "text" } }
                    ] }
                ] }
            ] })
        };
        assert!(shown(&form("greeting", "Greeting")));
        let hidden = json!({ "version": 1, "title": "t", "body": [
            { "type": "form", "action": "x", "submit_label": "Go", "fields": [
                { "name": "token", "label": "Token", "input": { "kind": "hidden", "value": "abc" } }
            ] }
        ] });
        assert!(shown(&hidden), "hidden fields collect nothing");
        assert!(!shown(&form("password", "Password")));
        assert!(shown(&json!({ "version": 1, "title": "t" })));
        let loose = json!({ "title": "t", "body": [{ "type": "section", "input": { "kind": "password" } }] });
        let id = Identifier::new("hello").expect("id");
        assert!(withhold_forms(&id, &mut loose.clone(), Shown::ToVisitors).is_err());
    }

    /// What says in sight what goes in counts as much as the label. The honest ones are those of
    /// published plugins.
    #[test]
    fn a_placeholder_or_description_may_not_ask_for_a_secret_either() {
        for (key, said, label_hidden, allowed) in [
            ("placeholder", "Your password", true, false),
            ("placeholder", "Your password", false, false),
            ("description", "Enter your PIN.", false, false),
            ("description", "Your token", true, false),
            ("placeholder", "Town", true, true),
            ("description", "Paste your session cookie", false, false),
            ("description", "The tokens you were sent", false, false),
            ("description", "Such as X-Api-Key.", false, true),
        ] {
            let mut field = json!({ "name": "x", "label": "Answer",
                "layout": { "label_hidden": label_hidden }, "input": { "kind": "text" } });
            field[key] = json!(said);
            let document = json!({ "title": "t", "body": [
                { "type": "form", "action": "x", "submit_label": "Go", "fields": [field] }
            ] });
            assert_eq!(shown(&document), allowed, "{key}: {said}");
        }
        // Whoever runs the site sets up what a plugin does with cookies.
        let document = json!({ "title": "t", "body": [
            { "type": "form", "action": "x", "submit_label": "Go", "fields": [
                { "name": "x", "label": "Name", "input": { "kind": "text" },
                    "description": "Of the cookie, or of the service." }
            ] }
        ] });
        assert!(shown_in(&document, Shown::InAdministration));
        assert!(!shown(&document));
    }

    /// A field is judged by what it is: what is only chosen or ticked may speak of cookies.
    #[test]
    fn a_choice_about_cookies_asks_for_no_secret() {
        for (kind, label, allowed) in [
            ("checkbox", "Import the cookie notice", true),
            ("checkbox", "Show the password rules", true),
            ("select", "Cookie banner", true),
            ("radio", "End the session after", true),
            ("checkboxes", "Cookie groups", true),
            ("select", "Pay by credit card or on delivery", true),
            ("select", "First digit of your PIN", false),
            ("radio", "Your password", false),
            ("text", "Session cookie", false),
            ("textarea", "Your cookie", false),
            ("password", "City", false),
        ] {
            let document = json!({ "title": "t", "body": [
                { "type": "text", "text": "Before" },
                { "type": "form", "action": "x", "submit_label": "Go", "fields": [
                    { "name": "x", "label": label, "input": { "kind": kind } }
                ] }
            ] });
            assert_eq!(shown(&document), allowed, "{kind} / {label}");
        }
    }

    /// Interface 0.3's containers and inputs do not hide a field that asks for a secret, and an
    /// input that conceals what is typed asks for one whatever it is called.
    #[test]
    fn nested_and_concealed_fields_asking_for_secrets_are_not_shown() {
        let form = |field: serde_json::Value| json!({ "type": "form", "action": "x", "submit_label": "Go", "fields": [field] });
        let harmless = json!({ "name": "city", "label": "City", "input": { "kind": "text" } });
        let secret = json!({ "name": "x", "label": "Password", "input": { "kind": "text" } });
        let concealed = json!({ "name": "x", "label": "X", "input": { "kind": "password" } });
        for (field, allowed) in [(harmless, true), (secret, false), (concealed, false)] {
            let repeated = json!({ "name": "people", "label": "People", "input":
                { "kind": "repeat", "max": 3, "fields": [field.clone()] } });
            for body in [
                json!([{ "type": "columns", "columns": [[form(field.clone())], []] }]),
                json!([{ "type": "tabs", "tabs": [{ "title": "T", "children": [form(field.clone())] }] }]),
                json!([{ "type": "popup", "id": "p", "title": "T", "trigger": { "on": "exit" },
                    "children": [form(field.clone())] }]),
                json!([form(repeated)]),
            ] {
                let document = json!({ "version": 1, "title": "t", "body": body });
                assert_eq!(shown(&document), allowed, "{document}");
            }
        }
    }
}
