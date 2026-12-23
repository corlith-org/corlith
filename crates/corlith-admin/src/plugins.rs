//! `Admin/Plugins/Index` (install, enable with consent, disable, uninstall, switch between
//! installed versions) and the generic plugin route rendering `Admin/Plugins/Page`.

use std::collections::{BTreeSet, HashMap};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderName, HeaderValue, Method as HttpMethod, StatusCode};
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, Identifier, Text, msg};
use corlith_http::session::{self as flash, Flash, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance;
use corlith_kernel::governance::plugins::PROBATION_REASON;
use corlith_kernel::host::{kv_namespace, plugin_principal};
use corlith_kernel::plugins::{
    Integrity, PluginOverview, Recoverable, Removal, RemovalConfirmation, Requirement, TrustState,
    key_fingerprint, parse_version,
};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_plugin::manifest::Method;
use corlith_plugin::ui::{FormMethod, UiNode};
use corlith_plugin::{
    Capability, InstalledPlugin, PluginRequest, PluginReview, PluginStatus, RecoveryDecision,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::PLUGIN_ADMINISTER;
use crate::support::{admin, done, parse_name};
use crate::view::rekey;

const INDEX: &str = "/admin/plugins";
/// The themes page: where a theme package's lifecycle actions return.
const THEMES_INDEX: &str = "/admin/themes";

/// Where the actions on a package return: the themes page for a theme, else the plugins page.
fn index_for(manifest: &corlith_plugin::Manifest) -> &'static str {
    if manifest.is_theme() {
        THEMES_INDEX
    } else {
        INDEX
    }
}

/// [`index_for`] the installed package `id` (the plugins page when it is not installed).
async fn index_of(ctx: &AppContext, id: &Identifier) -> &'static str {
    match ctx.plugins.list().await {
        Ok(list) => list
            .iter()
            .find(|plugin| &plugin.id == id)
            .map_or(INDEX, |plugin| index_for(&plugin.manifest)),
        Err(_) => INDEX,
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
    granted: bool,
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
    permission: String,
}

#[derive(Debug, Serialize)]
struct SettingView {
    name: String,
    title: String,
    description: String,
    required: bool,
    set: bool,
    /// `string`, `integer`, `number` or `boolean`.
    kind: &'static str,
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
    version: String,
    trust: &'static str,
    capabilities: Vec<CapabilityView>,
    hooks: Vec<HookView>,
    permissions: Vec<PermissionView>,
    declared_routes: Vec<DeclaredRouteView>,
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

fn rfc3339(seconds: u64) -> Option<String> {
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

fn declared_route_views(review: &PluginReview, mount: &str) -> Vec<DeclaredRouteView> {
    review
        .routes
        .iter()
        .map(|route| DeclaredRouteView {
            method: route.method.to_string(),
            path: format!("{mount}{}", route.path),
            permission: route.permission.clone(),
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
                    granted: plugin.granted.contains(&capability.capability),
                })
                .collect(),
            hooks: hook_views(review),
            permissions: permission_views(review),
            declared_routes: declared_route_views(review, &mount),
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
                    granted: plugin.granted.contains(capability),
                })
                .collect(),
            routes: manifest
                .routes
                .iter()
                .filter(|route| route.method == Method::Get && !route.path.contains('{'))
                .map(|route| RouteView {
                    path: format!("{mount}{}", route.path),
                    label: if route.path.is_empty() {
                        manifest.name.clone()
                    } else {
                        route.path.clone()
                    },
                })
                .collect(),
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

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let mut plugins = Vec::new();
    // Theme packages are listed on the themes page (`crate::themes`).
    for overview in ctx.plugins.overview().await? {
        if overview.plugin.manifest.is_theme() {
            continue;
        }
        let storage = storage(&ctx, &overview.plugin.id).await?;
        let removal = ctx.plugins.removal(&overview.plugin.id).await?;
        let recoverable = ctx.plugins.recoverable(&overview.plugin.id).await?;
        plugins.push(PluginInfo::new(
            &overview,
            storage,
            &ctx.config,
            removal,
            &recoverable,
        ));
    }
    let keys = governance::publisher_keys(&ctx).await?;
    inertia
        .render(
            "Admin/Plugins/Index",
            Props::new()
                .value("plugins", plugins)
                .value("allow_unsigned", ctx.settings.plugins.allow_unsigned)
                .value("max_upload_bytes", max_upload_bytes(&ctx))
                .value("publisher_keys", keys)
                .value("ledger_authenticated", ctx.plugins.ledger_authenticated())
                // A configured key waits for `corlith plugin ledger-adopt` (sixth review W3).
                .value(
                    "ledger_adoption_pending",
                    ctx.warnings
                        .has(corlith_kernel::warnings::LEDGER_ADOPTION_PENDING),
                ),
        )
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
        return Ok(inertia.redirect(index_for(&installed.manifest)));
    }
    done(
        &inertia,
        &session,
        msg!(
            "admin-plugins-installed",
            name = &installed.manifest.name,
            version = installed.version.to_string()
        ),
        index_for(&installed.manifest),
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
        index_for(&plugin.manifest),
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
        back,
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
        msg!("admin-plugins-enabled", id = id.as_str()),
        back,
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
        msg!("admin-plugins-disabled", id = id.as_str()),
        back,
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
    let back = index_of(&ctx, &id).await;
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
        back,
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
        INDEX,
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
    input: Input,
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
        INDEX,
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
    Ok(inertia.redirect(index_for(&plugin.manifest)))
}

/// `/plugins/{id}` â `/plugins/{id}/` (the mount itself ends with a slash).
pub async fn mount_redirect(
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let id = parse_name(&id)?;
    Ok(inertia.redirect(&format!("/plugins/{id}/")))
}

/// Percent-encode for `application/x-www-form-urlencoded`.
fn form_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                char::from(byte).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// A JSON object body (how the Inertia client submits forms) as the urlencoded form the
/// plugin SDK's `Request::form()` reads: strings as-is, numbers and booleans as text,
/// `null` as empty, arrays as repeated keys, nested objects as JSON text.
pub fn json_to_form(object: &serde_json::Map<String, Value>) -> String {
    fn text(value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }
    let mut pairs = Vec::new();
    for (key, value) in object {
        match value {
            Value::Array(items) => pairs.extend(items.iter().map(|item| (key, text(item)))),
            other => pairs.push((key, text(other))),
        }
    }
    pairs
        .into_iter()
        .map(|(key, value)| format!("{}={}", form_encode(key), form_encode(&value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Largest JSON body of a request to a plugin: read, it takes many times its size in memory.
const MAX_JSON_BYTES: usize = 512 * 1024;

/// Any method on `/plugins/{id}/{*path}`: permission from the manifest route, then the body
/// (none for a page that is only asked for, JSON within [`MAX_JSON_BYTES`]), then the sandbox.
/// A UI document renders `Admin/Plugins/Page`; other content is returned as is (with the plugin
/// crate's filtered, hardened headers).
pub async fn route(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(params): Path<HashMap<String, String>>,
    inertia: Inertia,
    mut request: Request,
) -> Result<Response, HttpError> {
    let id = parse_name(params.get("id").map(String::as_str).unwrap_or_default())?;
    let path = params.get("path").cloned().unwrap_or_default();
    let parts = inertia.parts();
    let asking = plugin_principal(&ctx.permissions, &principal);
    ctx.plugins
        .admits(&id, parts.method.as_str(), &path, &asking)
        .await?;
    let mut headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect();
    let is_json = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if matches!(parts.method, HttpMethod::GET | HttpMethod::HEAD) {
        DefaultBodyLimit::max(0).apply(&mut request);
    } else if is_json {
        DefaultBodyLimit::max(MAX_JSON_BYTES).apply(&mut request);
    }
    let mut body = match Bytes::from_request(request, &()).await {
        Ok(body) => body.to_vec(),
        Err(refused) => return Ok(refused.into_response()),
    };
    if is_json && let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(&body) {
        body = json_to_form(&object).into_bytes();
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case(CONTENT_TYPE.as_str()));
        headers.push((
            CONTENT_TYPE.as_str().to_owned(),
            "application/x-www-form-urlencoded".to_owned(),
        ));
    }
    let request = PluginRequest {
        method: parts.method.as_str().to_owned(),
        path,
        query: parts.uri.query().unwrap_or_default().to_owned(),
        headers,
        body,
        principal: asking,
    };
    let response = ctx.plugins.handle_request(&id, request).await?;
    if let Some(document) = response.ui {
        check_document(
            &id,
            &serde_json::to_value(&document).map_err(Error::internal)?,
        )?;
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
                    .value("document", document),
            )
            .await?;
        corlith_http::inertia::set_page_status(&mut page, document_status(response.status));
        return Ok(page);
    }
    let mut raw = Response::new(Body::from(response.body));
    *raw.status_mut() = StatusCode::from_u16(response.status).unwrap_or(StatusCode::OK);
    // Hardened by the plugin crate (`corlith_plugin::response`): allow-listed and unique
    // by name, so each is set (never appended beside another value).
    for (name, value) in response.headers {
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::from_str(&value)) {
            raw.headers_mut().insert(name, value);
        }
    }
    Ok(raw.into_response())
}

/// Whether a plugin's page holds a form that posts, for which a visitor needs a CSRF token.
fn posts(nodes: &[UiNode]) -> bool {
    nodes.iter().any(|node| match node {
        UiNode::Form(form) => form.method != FormMethod::Get,
        UiNode::Section { children, .. } => posts(children),
        UiNode::Heading { .. }
        | UiNode::Text { .. }
        | UiNode::KeyValue { .. }
        | UiNode::Table { .. }
        | UiNode::Notice { .. }
        | UiNode::Link { .. } => false,
    })
}

/// The status of a page rendered from a plugin's UI document: the plugin's own status when
/// it is a success or an error (a "not found" document is a 404 page), otherwise 200 â a
/// document is a page, so an informational or redirect status cannot describe it.
fn document_status(status: u16) -> StatusCode {
    match StatusCode::from_u16(status) {
        Ok(status)
            if status.is_success() || status.is_client_error() || status.is_server_error() =>
        {
            status
        }
        _ => StatusCode::OK,
    }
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

/// Words that mark a form field as asking for a secret. A plugin page is third-party
/// content on the site's own origin: it must never be able to phish for credentials.
pub const SENSITIVE_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pass",
    "pwd",
    "secret",
    "token",
    "otp",
    "totp",
    "mfa",
    "2fa",
    "pin",
    "cvv",
    "cvc",
    "ssn",
    "credential",
    "credentials",
    "apikey",
    "api_key",
    "private_key",
    "csrf",
    "xsrf",
    "session",
    "cookie",
    "card_number",
    "iban",
    // The same in other languages a label may use.
    "passwort",
    "kennwort",
    "contraseña",
    "senha",
    "wachtwoord",
    "parola",
    "hasło",
    "пароль",
    "密码",
    "パスワード",
    "motdepasse",
];

/// A field name or label as the check (and the page) sees it: compatibility-normalized
/// and case-folded (`corlith_auth::fold_identifier`), with invisible formatting
/// characters (zero-width spaces and joiners, soft hyphens, bidirectional marks) removed,
/// so `pa\u{200B}ssword` or a fullwidth `ï¼°ï¼¡ï¼³ï¼³ï¼·ï¼¯ï¼²ï¼¤` reads as `password`
/// (second review L1).
pub fn normalize_label(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{00AD}'
                    | '\u{034F}'
                    | '\u{061C}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
        })
        .collect();
    corlith_auth::fold_identifier(&visible)
}

/// Whether a field `name` or `label` asks for a secret (see [`SENSITIVE_WORDS`]):
/// any `_`-separated part of the name, or any word of the label, compared case-insensitively,
/// plus `api_key`/`private_key`/`card_number` as whole names.
pub fn is_sensitive_field(name: &str, label: &str) -> bool {
    let name = normalize_label(name);
    let label = normalize_label(label);
    // "mot de passe", "pass word": also compared with the spaces removed.
    let squeezed: String = label.split_whitespace().collect();
    if SENSITIVE_WORDS.contains(&squeezed.as_str()) {
        return true;
    }
    let words = name
        .split('_')
        .map(str::to_owned)
        .chain(std::iter::once(name.clone()))
        .chain(
            label
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_owned),
        );
    let label_joined = label.split_whitespace().collect::<Vec<_>>().join("_");
    words
        .chain(std::iter::once(label_joined))
        .any(|word| SENSITIVE_WORDS.contains(&word.as_str()))
}

/// Refuse a UI document whose forms ask for anything secret (by field name or label).
fn check_document(id: &Identifier, document: &Value) -> Result<(), Error> {
    fn walk(node: &Value, found: &mut Vec<String>) {
        match node {
            Value::Object(map) => {
                if map.get("type") == Some(&json!("form"))
                    && let Some(Value::Array(fields)) = map.get("fields")
                {
                    for field in fields {
                        let text = |key: &str| field.get(key).and_then(Value::as_str).unwrap_or("");
                        // Hidden fields are not typed by the visitor: they collect nothing.
                        let hidden = field.pointer("/input/kind") == Some(&json!("hidden"));
                        if !hidden && is_sensitive_field(text("name"), text("label")) {
                            found.push(text("name").to_owned());
                        }
                    }
                }
                map.values().for_each(|value| walk(value, found));
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(document, &mut found);
    if found.is_empty() {
        return Ok(());
    }
    tracing::warn!(plugin = %id, fields = ?found, "plugin page asks for secrets; refused");
    Err(Error::plugin(format!(
        "plugin `{id}` returned a form asking for secrets ({}); plugin pages may not ask for \
         passwords, tokens or payment details",
        found.join(", ")
    )))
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
    use super::*;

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
        let posts_in = |body: Value| {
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
        let section = |children: Value| json!({ "type": "section", "children": children });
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

    #[test]
    fn forms_asking_for_secrets_are_refused() {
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
        ] {
            assert!(is_sensitive_field(name, label), "{name} / {label}");
        }
        for (name, label) in [
            ("name", "Who should we greet?"),
            ("title", "Title"),
            ("count", "How many?"),
            ("email", "Email"),
        ] {
            assert!(!is_sensitive_field(name, label), "{name} / {label}");
        }
        let id = Identifier::new("hello").expect("id");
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
        assert!(check_document(&id, &form("greeting", "Greeting")).is_ok());
        let hidden = json!({ "version": 1, "title": "t", "body": [
            { "type": "form", "action": "x", "submit_label": "Go", "fields": [
                { "name": "token", "label": "Token", "input": { "kind": "hidden", "value": "abc" } }
            ] }
        ] });
        assert!(
            check_document(&id, &hidden).is_ok(),
            "hidden fields collect nothing"
        );
        let refused = check_document(&id, &form("password", "Password"));
        assert!(
            matches!(&refused, Err(Error::Plugin(message)) if message.contains("password")),
            "{refused:?}"
        );
        assert!(check_document(&id, &json!({ "version": 1, "title": "t" })).is_ok());
    }

    #[test]
    fn json_bodies_become_forms() {
        let Value::Object(object) = json!({
            "name": "Ada & Bob", "n": 3, "on": true, "none": null, "tags": ["a", "b c"], "o": { "k": 1 }
        }) else {
            panic!("object")
        };
        assert_eq!(
            json_to_form(&object),
            "n=3&name=Ada+%26+Bob&none=&o=%7B%22k%22%3A1%7D&on=true&tags=a&tags=b+c"
        );
    }
}
