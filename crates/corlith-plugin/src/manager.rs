//! [`PluginManager`]: install, enable, disable, upgrade, roll back, uninstall and call
//! plugins.
//!
//! Installed packages live in `<plugins.dir>/<id>/<version>/`; the installed/enabled/
//! granted state lives in a [`PluginStateStore`]. Enabling a plugin registers its declared
//! hooks on the [`HookBus`] (provider `plugin:<id>`, through the plugin's slot: see
//! [`crate::invoker`]) and its declared permissions in the [`PermissionRegistry`];
//! disabling removes both.
//!
//! **Versions.** Several versions of a plugin stay installed side by side. Installing only
//! ever moves forward (a lower or equal version is refused, so an attacker who can feed
//! the installer cannot roll a site back to a vulnerable release); going back is the
//! explicit administrator action [`activate`](PluginManager::activate) /
//! [`rollback`](PluginManager::rollback). The newest [`DEFAULT_RETAINED_VERSIONS`]
//! versions are kept, and never the active or the previous-active one is deleted.
//!
//! **Start, then swap.** No lifecycle operation replaces the running version before the
//! new one is proven: every version change (install, enable, activate, rollback,
//! approval) prepares the new version completely first — files verified, component
//! compiled, interface, grants, hooks and permissions checked, invoker built — and only
//! then swaps it in, atomically. If preparing fails, the running version keeps running
//! and the failure is returned (or, for an upgrade, recorded on a staged candidate with
//! the reason); a plugin is never silently disabled.
//!
//! **Review happens beside the running version.** A candidate that needs an
//! administrator — it widens what the plugin can do, could not be started, or is signed by
//! another key than the one pinned for its id — is *staged*: kept in a candidate directory
//! of its own beside the running version, which keeps running and keeps its hooks. The
//! active record and the version history do not change until an administrator
//! [`approve`](PluginManager::approve)s it; [`reject`](PluginManager::reject) drops it
//! without a trace. A candidate from another publisher can neither displace one from the
//! pinned publisher nor block the pinned publisher's next release (staged versions are
//! never compared against).
//!
//! **Publisher pins** live in the append-only ledger of the state
//! ([`crate::state::PublisherLedger`]), not on the replaceable active record: they survive
//! upgrades, rollbacks and uninstalls. Only a rotation statement signed by the pinned key
//! ([`crate::package::RotationStatement`]) moves the pin without review; an administrator's
//! approval of another key's version re-pins too, and inherits nothing (the administrator
//! grants afresh).
//!
//! **Dependencies** ([`crate::deps`]) are checked on every lifecycle change. A dependent
//! never blocks an upgrade of its dependency: when the new active version leaves an
//! enabled dependent's range, the change proceeds and the dependent is stopped, marked as
//! needing review with the reason, and *held* (below). An upgrade that would suspend an
//! enabled dependent of another publisher is staged for review instead.
//!
//! **Absence is never fail-open.** A security-critical plugin (one with restriction hooks,
//! [`HookPolicy::restrictions`]) that is meant to be enabled but not running — held after
//! a dependency upgrade, failed at boot (missing or corrupt files, unmet dependencies, a
//! failed start probe), signer revoked or no longer trusted, not started by a rebuilt
//! manager — has its restriction hooks answered by denying stubs (provider
//! `plugin-hold:<id>`, apart from the plugin's own `plugin:<id>`) until an administrator
//! enables, disables or uninstalls it ([`InstalledPlugin::held`],
//! [`PluginReview::disable_warning`]).
//!
//! **Trust is re-checked at every start** (boot, enable, approve, activate) against the
//! site's settings and the permanent revocation list ([`PluginManager::revoke_key`]), and
//! every version is probed (instantiated, one harmless call) before it is swapped in.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use corlith_core::settings::PluginSettings;
use corlith_core::{
    Error, HookBus, HookHandler, Identifier, Permission, PermissionRegistry, Result, Text, msg,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

use crate::admission::{AdmissionStats, Clock, PrincipalClass, SiteAdmission};
use crate::assets::{self, PluginAsset};
use crate::bindings::corlith::plugin::types as wit;
use crate::capability::{Capability, Weight};
use crate::config::{self, SchemaHost};
use crate::declared::PieceCache;
use crate::deps;
use crate::hook_policy::{Classification, HookPolicy, HookReview, RestrictionHook};
use crate::host::Host;
use crate::host_services::Callee;
use crate::invoker::{ActivePlugin, HoldStub, Invoker, Probation, Slot, SlotHook, hold_provider};
use crate::limits::{ArchiveLimits, Limits};
use crate::manifest::{Manifest, Method, PermissionSpec, Route, provider_for};
use crate::package::{ASSETS_DIR, COMPONENT_FILE, MANIFEST_FILE, Package, Verification};
use crate::packages::{CallFrom, FilterHandler};
pub use crate::response::PluginResponse;
use crate::response::{WebhookReply, harden_response, harden_webhook};
use crate::restriction;
use crate::runtime::{CachedArtifact, CallContext, CompiledPlugin, Runtime};
use crate::sbom::Sbom;
use crate::scope::{NestedCall, Origin, RequestScope};
pub use crate::state::PluginStatus;
use crate::state::{
    Exemption, LedgerEntry, PinReason, PluginRecord, PluginState, PluginStateStore,
    PublisherChange, RetainedVersion, StagedCandidate, verify_ledger,
};

/// Why a plugin found on disk or in the state without any publisher ledger does not start.
const UNVOUCHED: &str = "the publisher ledger is missing although this plugin's files or \
                         records exist (treated as tampering); an administrator must review it";

/// Why a release needs review as a publisher change when the publisher ledger was damaged
/// (eighth review Y12).
const KEY_GONE: &str = "the publisher ledger is signed with a key that is not configured any \
     more, so nothing checks its entries; put the key back";

const STALE_PIN: &str = "the publisher ledger was tampered with, so the publisher key pinned for \
     this plugin may be stale (a later pin, such as a key rotation, may have been removed): its \
     signer is treated as a new publisher and needs an administrator's approval";

/// Why a plugin does not start while its publisher ledger waits for a ledger key to be adopted
/// ([`PluginManager::ledger_adoption_pending`]).
pub const LEDGER_ADOPTION_PENDING: &str = "the publisher ledger was written before its ledger key \
     was configured and waits for the key to be adopted; until then nothing it records is \
     trusted, so this plugin is held";

/// Why a plugin does not start while the key its publisher ledger was written with is missing
/// ([`PluginManager::ledger_key_missing`]).
pub const LEDGER_KEY_MISSING: &str = "the publisher ledger was written with a ledger key that is \
     missing now; until it is back nothing the ledger records can be checked, so this plugin is held";

/// Why a change that records publisher facts is refused while the ledger waits for its key to
/// be adopted (seventh review X13): an entry authenticated under the key before the adoption
/// would make the adoption impossible.
pub const REFUSED_WHILE_ADOPTION_PENDING: &str = "the publisher ledger waits for its ledger key \
     to be adopted: this change would record publisher facts (a pin, binding, exemption or soak \
     clock), which would make the adoption impossible, so it is refused until the key is adopted";

/// How many installed versions of a plugin are kept by default (the active one counts;
/// the previous-active one is kept in addition if it is older).
pub const DEFAULT_RETAINED_VERSIONS: usize = 3;

/// Which signatures an installation accepts, and how upgrades are decided.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstallPolicy {
    /// Accept unsigned packages and packages signed by unknown keys (with a warning).
    /// Never set in production (`Settings::validate` refuses it).
    pub allow_unsigned: bool,
    /// Hex ed25519 public keys of trusted publishers. An entry `<hex>@<prefix>` trusts
    /// the key only for the plugin id `<prefix>` and ids continuing it after an
    /// underscore (`…@acme` covers `acme` and `acme_forms`, never `acmecorp`; a prefix
    /// ending in `_` covers the ids starting with it); a bare key is trusted for every id.
    /// Malformed entries (not 64 hex digits, an empty or invalid prefix) are never
    /// trusted and are refused by [`validate`](Self::validate).
    pub trusted_keys: Vec<String>,
    /// Revoked keys (hex): distinct from "not trusted" — nothing signed by one installs,
    /// even with `allow_unsigned`. The manager also keeps a permanent revocation list of
    /// its own ([`PluginManager::revoke_key`]).
    pub revoked_keys: Vec<String>,
    /// Decides, per package, whether an upgrade that needs no review is activated
    /// automatically, staged for review or refused (`None`: today's behaviour,
    /// [`InstallDecision::Auto`]).
    pub gate: Option<InstallGateRef>,
    /// Staged rollout: an upgrade that would activate automatically waits, staged, until
    /// its release is at least this old (`None`: no minimum age). See
    /// [`ReleaseAgePolicy`].
    pub release_age: Option<ReleaseAgePolicy>,
}

/// A site-side minimum release age (staged rollout with a soak period).
///
/// **What it addresses.** A publisher key that is stolen, or a publishing pipeline that
/// is compromised, ships a malicious release within the plugin's existing grants. Without
/// a soak period every site that upgrades automatically runs it at once. With one, an
/// auto-activatable upgrade is staged until it is [`minimum`](Self::minimum) old, measured
/// from the **later** of the publication time the publisher's signature covers
/// ([`crate::Package::sign_published`]) and when this site first saw exactly these
/// contents (by its own clock, recorded once in the append-only ledger: installing the same
/// contents again never moves it). A future publication time counts as now. Only a
/// registry's attestation verified against [`registry_keys`](Self::registry_keys) may start
/// it earlier (at the attestation's time) or skip it (`urgent`). Sites that wait give the publisher, the registry
/// and early adopters time to notice and revoke the key ([`PluginManager::revoke_key`])
/// before the release reaches them.
///
/// **What it does not address.** A patient attacker who waits out the soak period; a
/// malicious release nobody notices in time. (Backdating the signed publication time does
/// not help: the wait never starts before this site first saw the release.) It delays, it does not review: reviews of security-relevant changes stay
/// mandatory whatever this says ([`crate::restriction`]). The urgent-release exemption
/// needs a separately signed registry attestation ([`crate::ReleaseAttestation`]), never
/// the publisher's key alone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReleaseAgePolicy {
    /// How old a release must be before it activates automatically.
    pub minimum: std::time::Duration,
    /// What a release whose signature carries no publication time gets.
    pub undated: UndatedRelease,
    /// Per-plugin minimum ages instead of [`minimum`](Self::minimum) (zero: none).
    pub overrides: BTreeMap<Identifier, std::time::Duration>,
    /// Hex ed25519 keys of the registries whose `urgent` attestations skip the wait.
    pub registry_keys: Vec<String>,
    /// The current Unix time in seconds (`None`: the system clock). For tests.
    pub now: Option<u64>,
}

/// What a release without a signed publication time gets under a [`ReleaseAgePolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndatedRelease {
    /// The soak period runs from when this site first saw it (the default).
    #[default]
    SoakFromArrival,
    /// It waits for an administrator's approval.
    Review,
    /// No wait.
    Allow,
}

impl ReleaseAgePolicy {
    fn now(&self) -> u64 {
        self.now.unwrap_or_else(|| unix_now() / 1_000_000_000)
    }

    /// Why `package` must wait, with the time it may activate (`None` for "until an
    /// administrator approves"), or `None` when it need not wait. `clock` is the release's
    /// soak clock (from the ledger): when it last became eligible for automatic activation
    /// on this site. The soak never starts before it, whatever the publisher signed; a
    /// registry's attestation of an earlier release counts only for a release whose clock
    /// was never reset (it was eligible from the moment this site first had it).
    fn wait(
        &self,
        package: &Package,
        clock: Option<&crate::state::SoakClock>,
    ) -> Option<(String, Option<u64>)> {
        let minimum = self
            .overrides
            .get(&package.manifest.id)
            .copied()
            .unwrap_or(self.minimum)
            .as_secs();
        if minimum == 0 {
            return None;
        }
        let attested = package
            .attestation()
            .filter(|attestation| attestation.verifies(&self.registry_keys, package));
        if attested.is_some_and(|attestation| attestation.urgent) {
            tracing::warn!(plugin = %package.manifest.id, version = %package.manifest.version, "urgent release attested by a registry: no minimum release age");
            return None;
        }
        let now = self.now();
        let arrival = clock.and_then(|clock| clock.since).unwrap_or(now).min(now);
        let pristine = clock.is_none_or(|clock| !clock.reset);
        // Only a registry's attestation is evidence of an earlier release than this
        // site's clock, and only for a release this site never held back; the publisher's
        // own time can only make it later.
        let floor = match attested {
            Some(attestation) if pristine => attestation.issued_at.min(arrival),
            _ => arrival,
        };
        let from = match (package.published_at(), self.undated) {
            // A future publication time is clamped to now.
            (Some(published), _) => published.min(now).max(floor),
            (None, _) if attested.is_some() => floor,
            (None, UndatedRelease::Allow) => return None,
            (None, UndatedRelease::Review) => {
                return Some((
                    "carries no signed publication time, so the site's minimum release age \
                     cannot be measured; it waits for review"
                        .to_owned(),
                    None,
                ));
            }
            (None, UndatedRelease::SoakFromArrival) => floor,
        };
        let until = from.saturating_add(minimum);
        (now < until).then(|| {
            (
                format!(
                    "is younger than the site's minimum release age ({minimum} s, measured from \
                     {from}: the later of its signed publication time and when this site first \
                     saw it; may activate from {until}, Unix seconds)"
                ),
                Some(until),
            )
        })
    }
}

/// Anchors the kernel keeps outside the plugin database (in the settings) and passes to
/// [`PluginManager::open_anchored`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrustAnchors {
    /// An authoritative revocation list (lowercase hex key → reason): the manager uses
    /// the union of it and the ledger's, so emptying the ledger (and the state row) never
    /// erases a revocation. Mirror [`PluginManager::revoked_keys`] into it after every
    /// revocation.
    pub revoked_keys: BTreeMap<String, String>,
    /// The ledger head last exported with [`PluginManager::ledger_head`]: the ledger must
    /// still begin with exactly those entries, or it is treated as tampered with.
    pub ledger_head: Option<crate::state::LedgerHead>,
}

/// An administrator's decision to run an earlier version again despite its revoked (or
/// no longer trusted) signer ([`PluginManager::recover_version`]): itemised, so the kernel
/// can audit exactly what was decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryDecision {
    /// The installed version to run.
    pub version: semver::Version,
    /// Its recorded contents digest ([`InstalledVersion::contents_sha256`]), as shown.
    pub contents_sha256: String,
    /// Exactly the restrictions (hook names) the plugin supplied recently that this
    /// version does not ([`InstalledVersion::restrictions`] against the stub material):
    /// must match, item for item.
    pub accept_removed: Vec<String>,
    /// Why (for the audit record).
    pub reason: String,
}

/// What [`PluginManager::recover_version`] did: the kernel writes it to the audit log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecoveryRecord {
    pub id: Identifier,
    pub version: semver::Version,
    pub contents_sha256: String,
    /// The signer the decision overrides.
    pub signer: Option<String>,
    /// Why the signer would otherwise have been refused.
    pub overrides: Option<String>,
    /// The version that was active before.
    pub replaced: semver::Version,
    pub removed_restrictions: Vec<String>,
    pub reason: String,
}

/// One installed version a held plugin may run again ([`PluginManager::recoverable_versions`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecoverableVersion {
    pub version: semver::Version,
    /// The active version.
    pub current: bool,
    /// The recorded contents digest ([`RecoveryDecision::contents_sha256`]).
    pub contents_sha256: String,
    pub signer: Option<String>,
    /// Why its signer would otherwise be refused (`None`: it is not).
    pub signer_refused: Option<String>,
    /// The restrictions (hook names) it has with the grant it would run with.
    pub restrictions: Vec<String>,
    /// Exactly the restrictions recovering it removes: what
    /// [`RecoveryDecision::accept_removed`] must list.
    pub removes: Vec<String>,
}

/// A plugin, enabled or held, subscribed to hooks scoped to one subtype
/// ([`PluginManager::subtype_subscribers`]): renaming or deleting that subtype silently
/// unbinds them (hooks bind to the literal subtype name), so the kernel refuses the change
/// or lists exactly this for an itemised confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubtypeSubscriber {
    pub id: Identifier,
    pub version: semver::Version,
    /// The plugin is held (not running; its restrictions answered by denying stubs).
    pub held: bool,
    /// The subtype-scoped hooks it subscribes to (`entity.<type>.<subtype>.…`), sorted.
    pub hooks: Vec<String>,
    /// Those of its restrictions (hook names) that are scoped to the subtype: what the
    /// change would lift.
    pub restrictions: Vec<String>,
}

/// Where a plugin that binds to a subtype by name stands ([`SubtypeBinding::state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingState {
    /// Enabled and running.
    Enabled,
    /// Meant to be enabled but held: its restrictions are answered by denying stubs.
    Held,
    /// Installed but not meant to run (disabled, or awaiting review): enabling it after the
    /// subtype changed would acknowledge restrictions that bind to nothing.
    Disabled,
    /// A staged candidate (an upgrade awaiting review or its soak) that would subscribe;
    /// [`SubtypeBinding::version`] is the candidate's.
    Staged,
}

/// A plugin bound to one subtype by name in any state ([`PluginManager::subtype_bindings`]):
/// what the kernel warns about before renaming or deleting the subtype (it refuses the
/// change only for [`BindingState::Enabled`] and [`BindingState::Held`], as
/// [`PluginManager::subtype_subscribers`] lists them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubtypeBinding {
    pub id: Identifier,
    pub version: semver::Version,
    pub state: BindingState,
    /// The subtype-scoped hooks it subscribes (or would subscribe) to, sorted.
    pub hooks: Vec<String>,
    /// Those of its restrictions that are scoped to the subtype, sorted: for a disabled
    /// plugin or a candidate, what it would restrict with everything it requests granted.
    pub restrictions: Vec<String>,
}

/// What an administrator confirms before disabling or uninstalling a plugin
/// ([`PluginManager::disable_confirmation`]): bound to the version and consent digest
/// shown, and the restrictions disabling removes, item for item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisableConfirmation {
    pub version: semver::Version,
    /// [`InstalledPlugin::consent_sha256`] of that version (id, version, package contents
    /// and signer).
    pub consent_sha256: String,
    /// The restrictions (hook names) disabling or uninstalling it removes: its denying
    /// stubs' material, empty for a plugin that is not security-critical.
    pub restrictions: Vec<String>,
}

/// What [`PluginManager::enforce_probation`] did about one version that failed its
/// probation (report it to the administrators).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProbationEvent {
    pub id: Identifier,
    /// The version that failed.
    pub version: semver::Version,
    /// Traps and timeouts counted in its window.
    pub faults: u32,
    /// The version running again (`None`: none was restored; the plugin is held).
    pub rolled_back_to: Option<semver::Version>,
    /// Whether the failed version is staged for review.
    pub staged: bool,
    pub detail: String,
}

/// A version that failed its probation in this process, as a fact that outlives the manager
/// that saw it (ninth review Z3): the application keeps it across a reopen of the manager (a
/// change on another instance) until [`PluginManager::enforce_failed`] has recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedProbation {
    pub id: Identifier,
    /// The version that failed.
    pub version: semver::Version,
    /// The version it replaced.
    pub previous_version: semver::Version,
    /// Whether the version it replaced restricts at least as much (it is then restored;
    /// otherwise the plugin is held).
    pub revertible: bool,
    pub faults: u32,
}

/// The kernel events after which the kernel must move the shared decision epoch (inside
/// the same transaction, so every instance's next request observes it with
/// [`PluginManager::observe_decision_epoch`]): any entity, subtype or field change may be
/// what some plugin's restriction decision depends on (a membership, say). Authority
/// changes, configuration imports and plugin settings move it too.
pub const DECISION_INVALIDATING_EVENTS: &[&str] = &[
    "entity.saved",
    "entity.deleted",
    "entity.revision_reverted",
    "subtype.created",
    "subtype.updated",
    "subtype.deleted",
    "subtype.renamed",
    "field.created",
    "field.updated",
    "field.deleted",
];

/// What an [`InstallGate`] decides for one package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallDecision {
    /// As without a gate: an upgrade that changes nothing an administrator must see is
    /// activated at once; anything else is staged.
    Auto,
    /// Staged for review even if nothing else requires it.
    Stage,
    /// Refused.
    Refuse,
}

/// What an [`InstallGate`] decides from (computed before anything is written).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallReview {
    pub id: Identifier,
    pub version: semver::Version,
    /// `false` for a first install (which starts disabled anyway).
    pub upgrade: bool,
    /// Whether the package is security-critical ([`HookPolicy::restrictions`] or the
    /// manifest's declaration).
    pub security_critical: bool,
    /// The signing key (hex; `None`: unsigned).
    pub publisher: Option<String>,
    /// The key pinned for the id, if any.
    pub pinned_publisher: Option<String>,
    /// Signed by another key than the pinned one.
    pub publisher_change: bool,
    /// Capabilities requested beyond the current grant.
    pub added_capabilities: Vec<Capability>,
    /// Why the package needs review anyway (empty: it would auto-activate).
    pub reasons: Vec<String>,
    /// Enabled plugins activating it would suspend (dependents left out of range).
    pub suspends: Vec<Identifier>,
}

/// An install-time policy the kernel (or the project owner) provides: evaluated for every
/// package, defaulting to today's behaviour. It can only make an install stricter: a
/// package that needs review is staged whatever it answers.
pub trait InstallGate: Send + Sync {
    fn decide(&self, review: &InstallReview) -> InstallDecision;
}

/// A shared [`InstallGate`] (compared by identity).
#[derive(Clone)]
pub struct InstallGateRef(pub Arc<dyn InstallGate>);

impl std::fmt::Debug for InstallGateRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InstallGate")
    }
}

impl PartialEq for InstallGateRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for InstallGateRef {}

/// One `trusted_keys` entry: the key (lowercase hex) and its id prefix, if scoped.
fn parse_trusted_key(entry: &str) -> std::result::Result<(String, Option<String>), String> {
    let (key, prefix) = match entry.split_once('@') {
        None => (entry.trim(), None),
        Some((key, prefix)) => (key.trim(), Some(prefix.trim())),
    };
    if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "`{entry}` is not a trusted key (64 hex digits, optionally `@<id prefix>`)"
        ));
    }
    if let Some(prefix) = prefix
        && (prefix.is_empty()
            || !prefix.starts_with(|c: char| c.is_ascii_lowercase())
            || !prefix
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
    {
        return Err(format!(
            "`{entry}` has an invalid id prefix (a non-empty key prefix is required)"
        ));
    }
    Ok((key.to_ascii_lowercase(), prefix.map(str::to_owned)))
}

/// Whether a key scoped to `prefix` covers plugin `id`: the id itself, or ids continuing
/// it after an underscore (a prefix ending in `_` covers ids starting with it).
fn prefix_covers(prefix: &str, id: &str) -> bool {
    if prefix.ends_with('_') {
        return id.starts_with(prefix);
    }
    id == prefix
        || id
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('_'))
}

impl InstallPolicy {
    pub fn from_settings(settings: &PluginSettings) -> Self {
        Self {
            allow_unsigned: settings.allow_unsigned,
            trusted_keys: settings.all_trusted_keys(),
            revoked_keys: Vec::new(),
            gate: None,
            release_age: None,
        }
    }

    /// [`from_settings`](Self::from_settings), refusing malformed `trusted_keys` entries
    /// (settings load should use this).
    pub fn try_from_settings(settings: &PluginSettings) -> Result<Self> {
        let policy = Self::from_settings(settings);
        policy.validate()?;
        Ok(policy)
    }

    /// Refuse malformed `trusted_keys` entries: a key that is not 64 hex digits, or a
    /// scope with an empty or invalid id prefix (`<hex>@` would otherwise trust every id).
    pub fn validate(&self) -> Result<()> {
        let problems: Vec<String> = self
            .trusted_keys
            .iter()
            .filter_map(|entry| parse_trusted_key(entry).err())
            .collect();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::config(format!(
                "plugins.trusted_keys: {}",
                problems.join("; ")
            )))
        }
    }

    /// The trusted keys (lowercase hex) whose scope covers plugin `id`. Malformed entries
    /// trust nothing.
    pub fn keys_for(&self, id: &Identifier) -> Vec<String> {
        self.trusted_keys
            .iter()
            .filter_map(|entry| match parse_trusted_key(entry) {
                Ok((key, None)) => Some(key),
                Ok((key, Some(prefix))) if prefix_covers(&prefix, id.as_str()) => Some(key),
                Ok(_) => None,
                Err(problem) => {
                    tracing::warn!(%problem, "malformed trusted key ignored");
                    None
                }
            })
            .collect()
    }

    /// Whether `key` (hex) is on this policy's revocation list.
    pub fn revokes(&self, key: Option<&str>) -> bool {
        key.is_some_and(|key| {
            self.revoked_keys
                .iter()
                .any(|revoked| revoked.trim().eq_ignore_ascii_case(key))
        })
    }

    /// Whether a package with this verification outcome may be installed.
    pub fn check(&self, id: &Identifier, verification: &Verification) -> Result<()> {
        if self.revokes(verification.key()) {
            return Err(Error::access_denied(format!(
                "plugin `{id}` is signed by a revoked key"
            )));
        }
        match verification {
            Verification::Trusted { .. } => Ok(()),
            Verification::Invalid { reason } => Err(Error::access_denied(format!(
                "plugin `{id}` has an invalid signature: {reason}"
            ))),
            Verification::Unsigned | Verification::UntrustedKey { .. } if self.allow_unsigned => {
                tracing::warn!(
                    plugin = %id,
                    ?verification,
                    "INSTALLING A PLUGIN THAT IS NOT SIGNED BY A TRUSTED KEY \
                     (plugins.allow_unsigned is set; never do this in production)"
                );
                Ok(())
            }
            Verification::Unsigned => {
                Err(Error::access_denied(format!("plugin `{id}` is not signed")))
            }
            Verification::UntrustedKey { key } => Err(Error::access_denied(format!(
                "plugin `{id}` is signed by a key that is not trusted for this plugin id ({key})"
            ))),
        }
    }
}

/// Where the administration's menu leads for a running plugin ([`PluginManager::main_pages`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainPage {
    pub plugin: Identifier,
    /// The package's own word for it.
    pub label: String,
    pub href: String,
    /// What opening it takes.
    pub permission: String,
}

/// An installed plugin as shown to administrators.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InstalledPlugin {
    pub id: Identifier,
    pub version: semver::Version,
    pub status: PluginStatus,
    pub granted: BTreeSet<Capability>,
    pub verification: Verification,
    /// Whether the plugin is currently loaded and handling hooks and requests.
    pub active: bool,
    /// The installed manifest (a placeholder naming only id and version when
    /// [`error`](Self::error) is set).
    pub manifest: Manifest,
    /// SHA-256 of the installed `plugin.toml`.
    pub manifest_sha256: String,
    /// What consent to enable this version must name ([`PluginManager::enable_reviewed`]):
    /// covers the whole package (manifest, component, assets, SBOM) and its signer.
    pub consent_sha256: String,
    /// Set when this version is signed by another publisher key than the one pinned.
    pub publisher_change: Option<PublisherChange>,
    /// Whether the circuit breaker has suspended the plugin after repeated faults.
    pub suspended: bool,
    /// Why it needs review or is not running, one sentence each.
    pub review_reasons: Vec<String>,
    /// `true` when this describes a candidate staged for review (what an install or
    /// activation that needs review returns), not the running version.
    pub staged: bool,
    /// The candidate waiting for review beside this version, if any.
    pub candidate: Option<CandidateSummary>,
    /// Why the installed files could not be read (the plugin is listed anyway).
    pub error: Option<String>,
    /// Whether the plugin is security-critical (it restricts access, listings, saves or
    /// deletions, or declares itself so).
    pub security_critical: bool,
    /// Set while the plugin is meant to be enabled but is not running (held for review,
    /// its signer revoked or no longer trusted, it could not start): why. Its restriction
    /// hooks answer with denying stubs meanwhile, until an administrator enables, disables
    /// or uninstalls it.
    pub held: Option<String>,
}

/// A staged candidate, as listed beside the running version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CandidateSummary {
    pub version: semver::Version,
    pub verification: Verification,
    pub manifest_sha256: String,
    /// What [`PluginManager::approve`] must name.
    pub consent_sha256: String,
    pub publisher_change: Option<PublisherChange>,
    pub reasons: Vec<String>,
    /// An installed version an administrator asked to activate again.
    pub retained: bool,
    /// The restrictions (hook names) approving it would remove from the running
    /// version.
    pub removed_restrictions: Vec<String>,
    /// Set while it only waits for the site's minimum release age: when it may activate
    /// (Unix seconds).
    pub soak_until: Option<u64>,
}

/// Everything an administrator should see before granting a plugin its capabilities
/// ([`PluginManager::review`], [`PluginManager::review_candidate`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginReview {
    pub id: Identifier,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: semver::Version,
    /// SHA-256 of the manifest (shown for reference; consent names
    /// [`consent_sha256`](Self::consent_sha256)).
    pub manifest_sha256: String,
    /// Consent is bound to this digest: the whole package and its signer.
    pub consent_sha256: String,
    pub verification: Verification,
    pub publisher_change: Option<PublisherChange>,
    pub capabilities: Vec<CapabilityReview>,
    /// Every hook with what it lets the plugin see and change (given the requested
    /// capabilities), or why it is refused.
    pub hooks: Vec<HookReview>,
    pub routes: Vec<Route>,
    /// What else it declares, one sentence each: records and personal data it keeps, jobs,
    /// addresses open to everyone, webhooks, pieces, secrets
    /// ([`Manifest::declarations`]).
    pub declarations: Vec<Text>,
    /// The kinds of records it keeps, and how many of them may be about people.
    pub records: (usize, usize),
    pub permissions: Vec<PermissionSpec>,
    pub deprecations: Vec<String>,
    /// Why it needs review.
    pub reasons: Vec<String>,
    /// `true` for a staged candidate.
    pub staged: bool,
    /// Whether the plugin is security-critical: it restricts with [`restrictions`](Self::restrictions)
    /// (derived from its hooks and requested capabilities; no opt-out), or its manifest
    /// declares it.
    pub security_critical: bool,
    /// The hooks it restricts with: while it is meant to be enabled but not running, they
    /// deny or veto in its place.
    pub restrictions: Vec<String>,
    /// What disabling or uninstalling it means, for the confirmation screen: set for a
    /// security-critical plugin ("disabling this removes these restrictions: …").
    pub disable_warning: Option<String>,
    /// The restrictions (hook names) this version would remove: for a staged candidate,
    /// from the running version; for the installed version, from what its recent versions
    /// restricted (its stub material). Listed item for item on the review screen.
    pub removed_restrictions: Vec<String>,
}

/// One requested capability on the consent screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapabilityReview {
    pub capability: Capability,
    pub description: Text,
    pub sensitive: bool,
    /// The group of the consent screen it stands in.
    pub weight: Weight,
}

/// The files of a running theme package (see [`PluginManager::theme_files`]).
#[derive(Debug, Clone)]
pub struct ThemeFiles {
    /// The running version's manifest (its `theme` section is the declaration).
    pub manifest: Manifest,
    /// `id@version#contents digest`: changes whenever another version or other contents run.
    pub identity: String,
    /// Every asset, by path under `assets/`, as installed and verified.
    pub files: BTreeMap<String, Vec<u8>>,
}

/// One installed version of a plugin (see [`PluginManager::versions`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledVersion {
    pub version: semver::Version,
    /// The version in use.
    pub current: bool,
    /// The version [`PluginManager::rollback`] returns to.
    pub previous: bool,
    /// What was granted while this version was in use (for the current one: now).
    pub granted: BTreeSet<Capability>,
    pub verification: Verification,
    /// The contents digest recorded at install (what [`RecoveryDecision`] names).
    pub contents_sha256: Option<String>,
    /// The restrictions (hook names) it had while it was active.
    pub restrictions: Vec<String>,
}

/// What a plugin may learn about the visitor: never cookies, tokens or session data.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PluginPrincipal {
    pub user_id: Option<String>,
    pub permissions: BTreeSet<String>,
}

/// A request routed to a plugin (path relative to `/plugins/<id>/`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    /// All request headers; only an allow-listed subset is passed on.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub principal: PluginPrincipal,
    /// The site path the visitor reached the route at, if it is mounted at one.
    pub mount: Option<String>,
    /// Language of the page (empty: `en`).
    pub language: String,
    /// Which drawing of a form or button was sent, once the host opened its ticket
    /// ([`DRAWN_HEADER`]).
    pub drawn: Option<String>,
}

/// The header that tells a plugin which drawing of a form or button was sent
/// ([`PluginRequest::drawn`]). The host's own: what a browser sends under this name is dropped.
pub const DRAWN_HEADER: &str = "corlith-drawn";

/// The visitor behind `request` (whether the route is an administration one is known once it
/// is found).
fn scope_of(request: &PluginRequest, handle: Option<String>) -> RequestScope {
    RequestScope {
        account: request.principal.user_id.clone(),
        admin: false,
        changes: request.method != Method::Get.as_str(),
        handle,
    }
}

/// Request headers passed to plugins. Cookies, authorization and anything else that could
/// carry credentials are never forwarded.
const FORWARDED_REQUEST_HEADERS: &[&str] = &[
    "accept",
    "accept-language",
    "content-type",
    "if-match",
    "if-none-match",
    "if-modified-since",
    "user-agent",
];

/// The services the manager wires plugins into.
#[derive(Clone)]
pub struct PluginServices {
    pub runtime: Arc<Runtime>,
    pub host: Arc<dyn Host>,
    pub hooks: Arc<HookBus>,
    pub permissions: Arc<PermissionRegistry>,
    pub state: Arc<dyn PluginStateStore>,
}

impl std::fmt::Debug for PluginServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginServices").finish_non_exhaustive()
    }
}

/// Lifecycle and invocation of sandboxed plugins.
pub struct PluginManager {
    dir: PathBuf,
    limits: Limits,
    retain: usize,
    services: PluginServices,
    /// Persisted state; held across a whole lifecycle operation so they serialize.
    state: tokio::sync::Mutex<PluginState>,
    /// The bus slot of every running plugin.
    slots: RwLock<HashMap<Identifier, Arc<Slot>>>,
    policy: Arc<HookPolicy>,
    /// Admission state of this site (shared with every manager opened on it, see
    /// [`crate::admission`]).
    site: Arc<SiteAdmission>,
    /// The trust the site's settings give: re-checked whenever anything starts (boot,
    /// enable, approve, activate), so removing a key from `trusted_keys` stops what it
    /// signed.
    trust: InstallPolicy,
    /// Whether the state store keeps the publisher ledger apart
    /// ([`PluginStateStore::ledger`]).
    ledger_store: bool,
    /// Plugin ids found on disk while every publisher ledger was missing (tampering):
    /// whatever is installed under them needs review.
    unvouched: BTreeSet<Identifier>,
    /// The publisher ledger did not verify at open (a row removed, moved or copied, or the
    /// ledger cut back), so the pin replay arrived at may be stale for any id (eighth review
    /// Y12): `Some` with the ids pinned again after the damage, whose pins hold. For every
    /// other id an install or activation counts as a publisher change.
    pin_doubt: Option<BTreeSet<Identifier>>,
    /// Why a plugin meant to be enabled is not running (it failed to start).
    not_running: Mutex<HashMap<Identifier, String>>,
    /// Versions on probation, by plugin.
    probations: Mutex<HashMap<Identifier, Arc<Probation>>>,
    /// Authenticates every ledger entry this manager appends; with it, replay trusts only
    /// authenticated entries ([`crate::state::LedgerEntry`]).
    ledger_key: Option<crate::state::LedgerKey>,
    /// The ledger was written without the key this manager holds and can still be adopted
    /// ([`crate::state::adopt_ledger_key_decided`]): no entry is authenticated under the key
    /// and the chain verifies against its anchor. While it is, this manager appends nothing
    /// to the ledger and persists nothing at open (seventh review X13): one authenticated
    /// entry would make the adoption impossible for good.
    adoption_pending: bool,
    /// `adoption_pending` because the key is missing, not because it is new.
    key_missing: bool,
    /// Why the publisher ledger was not trusted as it stood when this manager opened.
    ledger_problem: Option<String>,
    /// While the adoption is pending: the state as loaded. Its ledger part (pins, bindings,
    /// exemptions, sightings, soak clocks) is what every save writes back, unchanged: this
    /// manager decides on the trusted (empty) view, but the row keeps what the open after the
    /// adoption compares with the ledger.
    pending_row: Option<PluginState>,
    /// Opened with [`open_without_writes`](Self::open_without_writes), and the open would have
    /// written something (a ledger append or a state save) that it skipped.
    open_skipped_writes: bool,
}

/// How to open a [`PluginManager`] beyond the site settings (every field optional).
#[derive(Clone, Default)]
pub struct ManagerOptions {
    /// Call limits (default: from the settings).
    pub limits: Option<Limits>,
    /// The hook classification the site uses (default: the core rules).
    pub hook_policy: Option<Arc<HookPolicy>>,
    /// The clock admission control reads (default: the system clock). Used when this
    /// manager creates the site's admission state; a live site keeps its clock.
    pub clock: Option<Arc<dyn Clock>>,
    /// A ledger with entries authenticated under a key is not opened without one as if it had
    /// none: every plugin is held and nothing is recorded until the key is back
    /// ([`PluginManager::ledger_key_missing`]). `false`: the ledger counts as unauthenticated.
    pub needs_its_ledger_key: bool,
}

impl std::fmt::Debug for ManagerOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManagerOptions")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for PluginManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginManager")
            .field("dir", &self.dir)
            .field("limits", &self.limits)
            .field("retain", &self.retain)
            .finish_non_exhaustive()
    }
}

/// A version ready to be swapped in: nothing about the running site has changed yet.
struct Prepared {
    active: Arc<ActivePlugin>,
    permissions: Vec<Permission>,
    artifact: Option<CachedArtifact>,
    /// What the version restricts with, given its grant.
    restrictions: Vec<RestrictionHook>,
    security_critical: bool,
}

/// What a commit replaced, to put it back if the state cannot be saved.
struct Committed {
    id: Identifier,
    previous: Option<Arc<ActivePlugin>>,
}

/// Dependents to stop because a new active version left their range: `(id, reason)`.
type Suspensions = Vec<(Identifier, String)>;

/// An install refused after it recorded what must be kept: the release's soak clock was reset
/// ([`PluginManager::install_recorded`], seventh review X14).
#[derive(Debug)]
pub struct InstallRefusal {
    /// The plugin and the version that was refused.
    pub id: Identifier,
    pub version: semver::Version,
    /// Why it was refused (what [`PluginManager::install`] returns).
    pub error: Error,
}

/// Why a retained version becomes the active one.
enum Activation {
    /// An administrator asked (activate, rollback): anything an administrator must see
    /// stages it for review instead.
    Requested,
    /// The version a failed probation replaced is restored, with what it had.
    Probation,
    /// An administrator's itemised recovery: exactly these contents run again despite
    /// their signer, with what they had.
    Recovery(Exemption),
}

/// What recovering one installed version runs and removes ([`PluginManager::recovery_plan`]).
struct RecoveryPlan {
    verification: Verification,
    contents: String,
    restrictions: Vec<String>,
    removed: Vec<String>,
}

/// What a version change removes from the restrictions a plugin supplies.
struct Weakening {
    removed: Vec<RestrictionHook>,
    drops_security_critical: bool,
    /// The old or the new version is security-critical.
    critical: bool,
}

impl Weakening {
    fn reasons(&self) -> Vec<String> {
        restriction::reasons(&self.removed, self.drops_security_critical)
    }
}

impl PluginManager {
    /// Open the manager: load the saved state and start every enabled plugin, dependencies
    /// first. A plugin that fails to start (or whose dependencies did not start, or whose
    /// signer is revoked or no longer trusted) is logged and left inactive — with its
    /// restriction hooks answered by denying stubs — and does not prevent startup.
    pub async fn open(settings: &PluginSettings, services: PluginServices) -> Result<Self> {
        Self::open_with_limits(settings, Limits::from_settings(settings), services).await
    }

    /// [`open`](Self::open) with explicit call limits.
    pub async fn open_with_limits(
        settings: &PluginSettings,
        limits: Limits,
        services: PluginServices,
    ) -> Result<Self> {
        Self::open_with_hook_policy(settings, limits, services, Arc::new(HookPolicy::new())).await
    }

    /// [`open_with_limits`](Self::open_with_limits) with the hook classification the site
    /// uses: the core rules plus whatever the kernel's modules registered for the hooks
    /// they fire (see [`crate::hook_policy`]). The policy stays shared: classifications
    /// registered later apply from the next dispatch.
    pub async fn open_with_hook_policy(
        settings: &PluginSettings,
        limits: Limits,
        services: PluginServices,
        policy: Arc<HookPolicy>,
    ) -> Result<Self> {
        Self::open_with_options(
            settings,
            services,
            ManagerOptions {
                limits: Some(limits),
                hook_policy: Some(policy),
                clock: None,
                ..ManagerOptions::default()
            },
        )
        .await
    }

    /// [`open`](Self::open) with [`ManagerOptions`]. Refuses malformed
    /// `plugins.trusted_keys` entries ([`InstallPolicy::validate`]).
    pub async fn open_with_options(
        settings: &PluginSettings,
        services: PluginServices,
        options: ManagerOptions,
    ) -> Result<Self> {
        Self::open_anchored(settings, services, options, TrustAnchors::default()).await
    }

    /// [`open_with_options`](Self::open_with_options) with the [`TrustAnchors`] the
    /// kernel keeps outside the database: the authoritative revocation list (the union of
    /// it and the ledger's applies) and the anchored ledger head (a ledger that no longer
    /// begins with it is tampering: every plugin found needs review, and those meant to
    /// run are held with their restrictions denying).
    ///
    /// The ledger's hash chain is verified ([`verify_ledger`]); a broken chain is
    /// tampering too. Once a ledger exists, nothing is imported from the mutable state row
    /// but revocations (which can only add denials): a pin, binding or exemption the state
    /// row has beyond the ledger is tampering for that plugin id.
    pub async fn open_anchored(
        settings: &PluginSettings,
        services: PluginServices,
        options: ManagerOptions,
        anchors: TrustAnchors,
    ) -> Result<Self> {
        Self::open_authenticated(settings, services, options, anchors, None).await
    }

    /// [`open_anchored`](Self::open_anchored) with the secret that authenticates the
    /// publisher ledger ([`crate::LedgerKey`], kept outside the database). With a key, every
    /// entry this manager appends carries an HMAC over the chained entry, and replay trusts
    /// only authenticated entries (or those an adoption checkpoint vouches for,
    /// [`crate::state::adopt_ledger_key`]): any other entry is tampering, so whoever can only
    /// write to the database cannot inject a pin, exemption or first sighting. Without one
    /// (`None`) the ledger is unauthenticated ([`ledger_authenticated`](Self::ledger_authenticated)).
    ///
    /// A ledger written before the key was configured must be adopted first, explicitly
    /// ([`crate::state::adopt_ledger_key`]); this never does it.
    pub async fn open_authenticated(
        settings: &PluginSettings,
        services: PluginServices,
        options: ManagerOptions,
        anchors: TrustAnchors,
        ledger_key: Option<crate::state::LedgerKey>,
    ) -> Result<Self> {
        Self::open_mode(settings, services, options, anchors, ledger_key, false).await
    }

    /// [`open_authenticated`](Self::open_authenticated) that writes nothing: no ledger append
    /// and no state save while it opens. When the open would have written something,
    /// [`open_skipped_writes`](Self::open_skipped_writes) says so and the manager must be
    /// dropped and opened again normally, under whatever serializes the caller's writes (the
    /// kernel's request path uses this to rebuild without waiting for the authority gate).
    pub async fn open_without_writes(
        settings: &PluginSettings,
        services: PluginServices,
        options: ManagerOptions,
        anchors: TrustAnchors,
        ledger_key: Option<crate::state::LedgerKey>,
    ) -> Result<Self> {
        Self::open_mode(settings, services, options, anchors, ledger_key, true).await
    }

    /// Whether this manager was opened without writes and skipped one
    /// ([`open_without_writes`](Self::open_without_writes)).
    pub fn open_skipped_writes(&self) -> bool {
        self.open_skipped_writes
    }

    async fn open_mode(
        settings: &PluginSettings,
        services: PluginServices,
        options: ManagerOptions,
        anchors: TrustAnchors,
        ledger_key: Option<crate::state::LedgerKey>,
        without_writes: bool,
    ) -> Result<Self> {
        let trust = InstallPolicy::try_from_settings(settings)?;
        let limits = options
            .limits
            .unwrap_or_else(|| Limits::from_settings(settings));
        // The one read that adopts the shared state (and so its revision).
        let loaded = services.state.load().await?;
        let ledger = services.state.ledger().await?;
        let site = services
            .runtime
            .site_admission(&settings.dir, &limits, options.clock);
        let key_missing = options.needs_its_ledger_key
            && ledger_key.is_none()
            && ledger
                .as_ref()
                .is_some_and(|raw| raw.iter().any(|entry| entry.mac().is_some()));
        let mut manager = Self {
            dir: settings.dir.clone(),
            limits,
            retain: DEFAULT_RETAINED_VERSIONS,
            services,
            state: tokio::sync::Mutex::new(PluginState::default()),
            slots: RwLock::new(HashMap::new()),
            policy: options
                .hook_policy
                .unwrap_or_else(|| Arc::new(HookPolicy::new())),
            site,
            trust,
            ledger_store: ledger.is_some(),
            unvouched: BTreeSet::new(),
            pin_doubt: None,
            not_running: Mutex::new(HashMap::new()),
            probations: Mutex::new(HashMap::new()),
            adoption_pending: match (&ledger, &ledger_key) {
                (Some(raw), Some(key)) => {
                    crate::state::adoption_possible(raw, key, anchors.ledger_head.as_ref())
                }
                _ => key_missing,
            },
            key_missing,
            ledger_problem: None,
            pending_row: None,
            open_skipped_writes: false,
            ledger_key,
        };
        if manager.adoption_pending {
            manager.pending_row = Some(loaded.clone());
        }
        if manager.ledger_store && manager.ledger_key.is_none() {
            tracing::warn!(
                "the publisher ledger is not authenticated (no ledger key): whoever can write \
                 to its store can append pins, exemptions and first sightings"
            );
        }
        let mut state = loaded.clone();
        let mut changed = state.migrate_ledger();
        // The authoritative revocations from the settings: the union applies.
        let anchored: BTreeMap<String, String> = anchors
            .revoked_keys
            .iter()
            .map(|(key, reason)| (key.trim().to_ascii_lowercase(), reason.clone()))
            .collect();
        if let Some(raw) = &ledger {
            // Only entries in their place in the single chain are replayed (a copy of an
            // authentic entry is never one); with a ledger key, only authenticated ones.
            let (trusted, untrusted) =
                crate::state::trusted_entries(raw, manager.ledger_key.as_ref());
            let entries = &trusted;
            let mut replayed = state.clone();
            replayed.adopt_ledger(entries);
            let mut found = manager.ids_on_disk().await;
            found.extend(state.plugins.keys().cloned());
            // Why nothing the state says about publishers is trusted (`None`: the ledger
            // holds), and which ids need review because of it.
            let mut tampered: Option<(String, BTreeSet<Identifier>)> = None;
            let mut missing: Vec<LedgerEntry> = Vec::new();
            if let Err(problem) = verify_ledger(raw, anchors.ledger_head.as_ref()) {
                manager.pin_doubt = Some(crate::state::repinned_after_damage(raw));
                tampered = Some((
                    format!(
                        "the publisher ledger was tampered with ({problem}); an administrator \
                         must review this plugin"
                    ),
                    found.clone(),
                ));
            } else if manager.adoption_pending {
                // Written before the key was configured, and still adoptable: nothing is
                // replayed and everything found is held until the operator decides on the
                // adoption. Nothing is recorded about it (no suspension, no ledger entry):
                // once adopted, the next open trusts the ledger and the plugins start as they
                // were (seventh review X13).
                tampered = Some((manager.why_waiting().to_owned(), found.clone()));
            } else if untrusted > 0 {
                // Entries only this installation's manager could have authenticated are
                // missing their code: appended by someone with the store's credentials (or
                // written before the key was adopted). Not replayed; everything is reviewed.
                tampered = Some((
                    format!(
                        "the publisher ledger has {untrusted} entries without a valid \
                         authentication code (appended outside this installation's manager, or \
                         written before its ledger key was adopted); an administrator must \
                         review this plugin"
                    ),
                    found.clone(),
                ));
            } else if entries.is_empty() {
                // No ledger at all beside plugin files or plugin records: tampering (the
                // ledger store never loses rows). Nothing the state says about publishers
                // is trusted; every plugin found needs review, and the ones meant to run
                // are held (their restriction hooks keep denying). With nothing found it is
                // a new site: what the state recorded seeds the ledger.
                if found.is_empty() {
                    missing = state.ledger_since(&replayed);
                } else {
                    tampered = Some((UNVOUCHED.to_owned(), found.clone()));
                }
            } else {
                // Once a ledger exists it alone says who publishes what; a fact only the
                // mutable state row has is injected (tampering), never imported.
                // Revocations can only add denials: the union applies.
                let injected = state.unledgered_ids(&replayed);
                if !injected.is_empty() {
                    tampered = Some((
                        "the plugin state records publisher facts its ledger does not \
                         (treated as tampering); an administrator must review this plugin"
                            .to_owned(),
                        injected,
                    ));
                }
            }
            // Revocations: the ledger's, the state row's and the anchored ones.
            let mut revocations = state.revoked_keys.clone();
            for (key, reason) in &anchored {
                revocations
                    .entry(key.clone())
                    .or_insert_with(|| reason.clone());
            }
            missing.extend(
                revocations
                    .iter()
                    .filter(|(key, _)| !replayed.revoked_keys.contains_key(*key))
                    .filter(|(key, _)| {
                        !missing.iter().any(|entry| {
                            matches!(entry, LedgerEntry::Revocation { key: known, .. } if known == *key)
                        })
                    })
                    .map(|(key, reason)| LedgerEntry::Revocation {
                        key: key.clone(),
                        reason: reason.clone(),
                        prev: None,
                        seq: None,
                        mac: None,
                    })
                    .collect::<Vec<_>>(),
            );
            if !key_missing
                && manager.ledger_key.is_none()
                && raw.iter().any(|entry| entry.mac().is_some())
            {
                manager.ledger_problem = Some(KEY_GONE.to_owned());
            }
            if let Some((why, ids)) = tampered {
                if !manager.adoption_pending {
                    manager.ledger_problem = Some(why.clone());
                }
                tracing::error!(plugins = ?ids, %why, "publisher ledger tampering: everything found needs review");
                let suspensions: Suspensions = ids
                    .iter()
                    .filter(|id| state.plugins.contains_key(*id))
                    .map(|id| (id.clone(), why.clone()))
                    .collect();
                if !suspensions.is_empty() && !manager.adoption_pending {
                    suspend(&mut state, &suspensions);
                    changed = true;
                }
                manager.unvouched.extend(ids);
            }
            let mut merged = entries.clone();
            if !missing.is_empty() {
                // Only revocations can be missing from an adoptable ledger (it is not empty):
                // they apply now and are appended by the first open after the adoption.
                if without_writes && !manager.adoption_pending {
                    manager.open_skipped_writes = true;
                } else if !manager.adoption_pending {
                    manager.append(&mut missing).await?;
                }
                merged.extend(missing);
            }
            state.adopt_ledger(&merged);
        }
        for (key, reason) in anchored {
            state.revoked_keys.entry(key).or_insert(reason);
        }
        let graph = manager.graph(&state);
        // Dependencies are judged against what actually started.
        let mut running: deps::Graph = graph
            .iter()
            .map(|(id, node)| {
                let mut node = node.clone();
                node.enabled = false;
                (id.clone(), node)
            })
            .collect();
        for id in deps::start_order(&graph) {
            let Some(node) = graph.get(&id) else {
                continue;
            };
            let unmet = deps::unmet(&running, &node.dependencies);
            let started = if !unmet.is_empty() {
                Err(deps::to_error(&id, "start", &unmet))
            } else {
                manager.boot(&mut state, &id).await
            };
            match started {
                Ok(recorded) => {
                    if let Some(node) = running.get_mut(&id) {
                        node.enabled = true;
                    }
                    changed |= recorded;
                }
                Err(error) => {
                    tracing::error!(plugin = %id, %error, "could not start plugin");
                    manager.not_running_because(&id, error.to_string());
                }
            }
        }
        if changed && without_writes && !manager.adoption_pending {
            manager.open_skipped_writes = true;
        } else if changed
            && !manager.adoption_pending
            && let Err(error) = manager.persist(&loaded, &state).await
        {
            tracing::warn!(%error, "could not record compile cache entries, restrictions or the publisher ledger");
        }
        manager.reconcile_holds(&state);
        *manager.state.lock().await = state;
        Ok(manager)
    }

    /// Start enabled plugin `id` at boot. Returns whether its record changed (compile
    /// cache entry, restrictions).
    async fn boot(&self, state: &mut PluginState, id: &Identifier) -> Result<bool> {
        let Some(record) = state.plugins.get(id).cloned() else {
            return Ok(false);
        };
        if let Some(problem) = self.signer_problem(
            state,
            id,
            &record.verification,
            record.contents_sha256.as_deref(),
        ) {
            return Err(Error::access_denied(problem));
        }
        if self.unvouched.contains(id) {
            return Err(Error::access_denied(if self.adoption_pending {
                self.why_waiting()
            } else {
                UNVOUCHED
            }));
        }
        let package = self.load_package(&record)?;
        let prepared = self.ready(&record, package).await?;
        let artifact = prepared.artifact.clone();
        let restrictions = prepared.restrictions.clone();
        let critical = prepared.security_critical;
        self.commit(id, prepared)?;
        let Some(saved) = state.plugins.get_mut(id) else {
            return Ok(false);
        };
        let mut changed = false;
        if artifact.is_some() && saved.artifact != artifact {
            saved.artifact = artifact;
            changed = true;
        }
        if saved.restrictions != restrictions || saved.security_critical != critical {
            saved.restrictions = restrictions;
            saved.security_critical = critical;
            changed = true;
        }
        Ok(changed)
    }

    /// Keep the newest `keep` installed versions of each plugin (at least 1; the active
    /// and previous-active versions are always kept) instead of
    /// [`DEFAULT_RETAINED_VERSIONS`].
    pub fn with_retained_versions(mut self, keep: usize) -> Self {
        self.retain = keep.max(1);
        self
    }

    /// The hook classification this manager enforces (shared; modules may register more).
    pub fn hook_policy(&self) -> &Arc<HookPolicy> {
        &self.policy
    }

    /// Wait until every background delivery (notifications and read-only deliveries,
    /// which run off the caller's path) has finished.
    pub async fn settle(&self) {
        self.site.settle().await;
    }

    /// What admission control has done to plugin `id` so far (`None`: it was never
    /// called). Survives manager rebuilds, disabling and version swaps.
    pub fn admission_stats(&self, id: &Identifier) -> Option<AdmissionStats> {
        self.site.stats(id)
    }

    /// Forget cached restriction decisions ([`crate::admission::DecisionCache`]) about
    /// `entity_type` (`None`: all of them). The kernel calls this when an entity of that
    /// type is saved or deleted, and when a plugin's configuration changes; a plugin's own
    /// state changes (start, stop, version swap, grant) clear its decisions by themselves.
    pub fn invalidate_decisions(&self, entity_type: Option<&str>) {
        self.site.invalidate(entity_type);
    }

    /// Revoke publisher key `key` (hex) for good, with the reason: it is recorded in the
    /// append-only ledger (distinct from removing it from `trusted_keys`, which a later
    /// settings change can undo), and every installed plugin it signed stops at once and
    /// is held — its restriction hooks deny in its place — until an administrator disables
    /// or uninstalls it; nothing it signed installs, starts, is approved or activated again.
    pub async fn revoke_key(&self, key: &str, reason: &str) -> Result<Vec<Identifier>> {
        let key = key.trim().to_ascii_lowercase();
        if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::invalid("key", msg!("plugin-key-hex-digits")));
        }
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        next.revoked_keys
            .entry(key.clone())
            .or_insert_with(|| reason.to_owned());
        self.persist(&state, &next).await?;
        *state = next;
        let signed: Vec<PluginRecord> = state
            .plugins
            .values()
            .filter(|record| {
                record
                    .publisher()
                    .is_some_and(|publisher| publisher.eq_ignore_ascii_case(&key))
                    // Contents an administrator re-authorised despite the signer keep running.
                    && self
                        .signer_problem(
                            &state,
                            &record.id,
                            &record.verification,
                            record.contents_sha256.as_deref(),
                        )
                        .is_some()
            })
            .cloned()
            .collect();
        for record in &signed {
            let why = format!("its signing key was revoked: {reason}");
            if self.is_running(&record.id) {
                self.not_running_because(&record.id, why.clone());
                self.hold(record, &why);
            }
        }
        tracing::error!(%key, %reason, plugins = signed.len(), "publisher key revoked");
        Ok(signed.into_iter().map(|record| record.id).collect())
    }

    /// Whether the publisher ledger is authenticated: kept apart from the state and
    /// opened with a [`crate::LedgerKey`] ([`open_authenticated`](Self::open_authenticated)).
    /// When `false` the kernel should warn: anyone who can write to the ledger store can
    /// append pins, exemptions and first sightings that replay trusts.
    pub fn ledger_authenticated(&self) -> bool {
        self.ledger_store && self.ledger_key.is_some()
    }

    /// The revoked publisher keys, with their reasons.
    pub async fn revoked_keys(&self) -> BTreeMap<String, String> {
        self.state.lock().await.revoked_keys.clone()
    }

    /// Save `next` in place of `before`: the ledger facts it adds go to the separate
    /// ledger store first (if the store has one), then the state.
    ///
    /// While the ledger waits for its key to be adopted, revocations are not appended (they
    /// apply at once from the state and the anchors, and the first open after the adoption
    /// appends them); any other ledger fact refuses the change
    /// ([`REFUSED_WHILE_ADOPTION_PENDING`]).
    async fn persist(&self, before: &PluginState, next: &PluginState) -> Result<()> {
        if self.ledger_store {
            let mut entries = next.ledger_since(before);
            if self.adoption_pending {
                entries.retain(|entry| !matches!(entry, LedgerEntry::Revocation { .. }));
            }
            if !entries.is_empty() {
                self.append(&mut entries).await?;
            }
        }
        match &self.pending_row {
            Some(row) => {
                let mut kept = next.clone();
                kept.publishers = row.publishers.clone();
                kept.exemptions = row.exemptions.clone();
                kept.first_seen = row.first_seen.clone();
                kept.soak_clocks = row.soak_clocks.clone();
                self.services.state.save(&kept).await
            }
            None => self.services.state.save(next).await,
        }
    }

    /// Whether installing `package` under `policy` compiles it against the per-signer compile
    /// budget: it is signed by a key other than the one pinned for its id (and carries no valid
    /// rotation from it). Only the install itself may compile such a package, after charging
    /// the budget; anything compiled ahead of the install (to keep it out of a lock) must skip
    /// it, or the budget would not bound the compiler's work (sixth review W9).
    pub async fn compile_is_budgeted(&self, package: &Package, policy: &InstallPolicy) -> bool {
        let verification = package.verify(&policy.keys_for(&package.manifest.id));
        self.pin_doubtful(&package.manifest.id)
            || foreign_signer(&*self.state.lock().await, package, &verification)
    }

    /// Whether the pin of `id` may be stale because the publisher ledger was damaged
    /// ([`pin_doubt`](Self::pin_doubt)).
    fn pin_doubtful(&self, id: &Identifier) -> bool {
        self.pin_doubt
            .as_ref()
            .is_some_and(|repinned| !repinned.contains(id))
    }

    /// `change` as decided against the pin, or, when the pin of `id` may be stale (eighth
    /// review Y12), always a change from the pinned key (if any) to `current`.
    fn doubted_change(
        &self,
        id: &Identifier,
        pinned: Option<&str>,
        current: Option<&str>,
        change: Option<PublisherChange>,
    ) -> Option<PublisherChange> {
        if self.pin_doubtful(id) {
            return Some(PublisherChange {
                previous: pinned.map(str::to_owned),
                current: current.map(str::to_owned),
            });
        }
        change
    }

    /// Why `change` needs review: another key, or a pin that may be stale.
    fn change_reason(&self, id: &Identifier, change: &PublisherChange) -> String {
        if self.pin_doubtful(id) {
            STALE_PIN.to_owned()
        } else {
            publisher_reason(change)
        }
    }

    /// Whether the publisher ledger waits for this manager's key to be adopted
    /// ([`crate::state::adopt_ledger_key_decided`]): it was written without the key, no entry
    /// is authenticated under it, and it verifies against its anchored head. Meanwhile every
    /// plugin is held, nothing is appended to the ledger, and changes that would record
    /// publisher facts are refused, so the adoption stays possible (seventh review X13).
    pub fn ledger_adoption_pending(&self) -> bool {
        self.adoption_pending
    }

    /// Whether the ledger was written with a key this manager was not given
    /// ([`ManagerOptions::needs_its_ledger_key`]). It then waits like one whose key is to be
    /// adopted ([`ledger_adoption_pending`](Self::ledger_adoption_pending) is true too): once
    /// the key is back, the next open finds everything as it was.
    pub fn ledger_key_missing(&self) -> bool {
        self.key_missing
    }

    fn why_waiting(&self) -> &'static str {
        if self.key_missing {
            LEDGER_KEY_MISSING
        } else {
            LEDGER_ADOPTION_PENDING
        }
    }

    /// What was wrong with the publisher ledger when this manager opened: it was tampered
    /// with, or it was signed with a key that is no longer configured. `None` while it holds,
    /// and while an adoption is pending
    /// ([`ledger_adoption_pending`](Self::ledger_adoption_pending)).
    pub fn ledger_problem(&self) -> Option<&str> {
        self.ledger_problem.as_deref()
    }

    /// Place `entries` right after the ledger as stored now (each records its position and
    /// names the entry before it; authenticated with the ledger key, if any) and append
    /// them. The first append to a ledger of entries written before positions were
    /// recorded is preceded by the one-time [`LedgerEntry::Upgraded`] marker.
    async fn append(&self, entries: &mut [LedgerEntry]) -> Result<()> {
        if self.adoption_pending {
            return Err(Error::conflict(REFUSED_WHILE_ADOPTION_PENDING));
        }
        let existing = self.services.state.ledger().await?.unwrap_or_default();
        let first = existing.len() as u64;
        let mut tip = crate::state::ledger_tip(&existing);
        let mut placed = Vec::with_capacity(entries.len() + 1);
        if crate::state::needs_upgrade(&existing) {
            placed.push(LedgerEntry::Upgraded {
                entries: first,
                digest: crate::state::head_of(&existing),
                prev: None,
                seq: None,
                mac: None,
            });
        }
        placed.extend(entries.iter().cloned());
        for (position, entry) in (first..).zip(placed.iter_mut()) {
            entry.place(tip, position);
            if let Some(key) = &self.ledger_key {
                entry.seal(key);
            }
            tip = crate::state::entry_hash(entry);
        }
        self.services.state.append_ledger(&placed).await?;
        let skip = placed.len() - entries.len();
        for (entry, sealed) in entries.iter_mut().zip(placed.into_iter().skip(skip)) {
            *entry = sealed;
        }
        Ok(())
    }

    /// The head of the publisher ledger as stored now, after verifying its hash chain:
    /// what the kernel anchors outside the database ([`TrustAnchors::ledger_head`]) after
    /// every lifecycle change. `None` when the store keeps no separate ledger.
    pub async fn ledger_head(&self) -> Result<Option<crate::state::LedgerHead>> {
        let Some(entries) = self.services.state.ledger().await? else {
            return Ok(None);
        };
        verify_ledger(&entries, None)
            .map(Some)
            .map_err(|problem| Error::conflict(format!("the publisher ledger: {problem}")))
    }

    /// Adopt the shared decision epoch the kernel keeps for every instance (moved inside
    /// the transaction of every change a restriction decision may depend on: an entity,
    /// subtype or field change ([`DECISION_INVALIDATING_EVENTS`]), an authority change, a
    /// configuration import, a plugin's settings). When it differs from the epoch this
    /// process last observed, every cached decision is forgotten, and a decision that was
    /// being made meanwhile is not cached. Call it once per request before any plugin
    /// decision is asked for.
    pub fn observe_decision_epoch(&self, epoch: u64) {
        if self.site.observe_epoch(epoch) {
            tracing::debug!(
                epoch,
                "decision epoch moved; cached plugin decisions forgotten"
            );
        }
    }

    /// The shared decision epoch this process last observed.
    pub fn decision_epoch(&self) -> u64 {
        self.site.epoch()
    }

    /// Why a package signed as `verification` must not run for plugin `id` (`None`: it
    /// may): its key is revoked (by the ledger or the site's policy), or the site's
    /// settings no longer trust it for this id.
    fn signer_problem(
        &self,
        state: &PluginState,
        id: &Identifier,
        verification: &Verification,
        contents: Option<&str>,
    ) -> Option<String> {
        let problem = self.signer_problem_of(state, id, verification);
        if problem.is_some()
            && !matches!(verification, Verification::Invalid { .. })
            && let Some(contents) = contents
            && state
                .exemptions
                .get(&contents.to_ascii_lowercase())
                .is_some_and(|exemption| &exemption.id == id)
        {
            // An administrator re-authorised exactly these contents (recover_version).
            return None;
        }
        problem
    }

    fn signer_problem_of(
        &self,
        state: &PluginState,
        id: &Identifier,
        verification: &Verification,
    ) -> Option<String> {
        let key = verification.key();
        if let Some(key) = key
            && let Some(reason) = state.revoked_keys.get(&key.to_ascii_lowercase())
        {
            return Some(format!("its signing key was revoked: {reason}"));
        }
        if self.trust.revokes(key) {
            return Some("its signing key is revoked by the site's policy".to_owned());
        }
        if self.trust.allow_unsigned {
            return None;
        }
        match verification {
            Verification::Trusted { key } => {
                if self
                    .trust
                    .keys_for(id)
                    .iter()
                    .any(|trusted| trusted.eq_ignore_ascii_case(key))
                {
                    None
                } else {
                    Some(format!(
                        "its signing key ({key}) is no longer trusted for this plugin id \
                         (plugins.trusted_keys)"
                    ))
                }
            }
            Verification::Invalid { reason } => Some(format!("its signature is invalid: {reason}")),
            _ => Some("it is not signed by a trusted key".to_owned()),
        }
    }

    /// Refuse to start a package `verification` signed, for plugin `id`.
    fn check_signer(
        &self,
        state: &PluginState,
        id: &Identifier,
        verification: &Verification,
        contents: Option<&str>,
    ) -> Result<()> {
        match self.signer_problem(state, id, verification, contents) {
            Some(problem) => Err(Error::access_denied(format!(
                "plugin `{id}` may not run: {problem}"
            ))),
            None => Ok(()),
        }
    }

    fn not_running_because(&self, id: &Identifier, why: String) {
        self.not_running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), why);
    }

    fn running_again(&self, id: &Identifier) {
        self.not_running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
    }

    fn is_running(&self, id: &Identifier) -> bool {
        self.slots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .is_some_and(|slot| slot.current().is_some())
    }

    /// Why plugin `record`, meant to be enabled, is not running (`None`: it is running,
    /// or it is not meant to be).
    fn held_reason(&self, record: &PluginRecord) -> Option<String> {
        let meant = record.status == PluginStatus::Enabled || record.hold.is_some();
        if !meant || self.is_running(&record.id) {
            return None;
        }
        record.hold.clone().or_else(|| {
            Some(
                self.not_running
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&record.id)
                    .cloned()
                    .unwrap_or_else(|| "it could not be started".to_owned()),
            )
        })
    }

    /// Register denying stubs for `record`'s restriction hooks (replacing earlier ones,
    /// never leaving a gap), then stop it: a security-critical plugin that is meant to be
    /// enabled is never simply absent.
    fn hold(&self, record: &PluginRecord, why: &str) {
        self.register_stubs(record, why);
        self.stop(&record.id);
    }

    fn register_stubs(&self, record: &PluginRecord, why: &str) {
        let provider = hold_provider(&record.id);
        let old = self.services.hooks.handlers_of(&provider);
        let restrictions = self.stub_material(record);
        if restrictions.is_empty() {
            self.release_stubs(&record.id);
            return;
        }
        if self.services.hooks.is_closed() {
            tracing::error!(plugin = %record.id, "the hook bus is closed: its restriction stubs cannot be registered (a closed bus must fail closed)");
        }
        for restriction in &restrictions {
            self.services.hooks.register(
                restriction.hook.clone(),
                provider.clone(),
                restriction.priority,
                Arc::new(HoldStub {
                    plugin: record.id.clone(),
                    restriction: restriction.clone(),
                    reason: why.to_owned(),
                }),
            );
        }
        self.services.hooks.remove_handlers(&provider, &old);
        self.site
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(record.id.clone());
        tracing::warn!(plugin = %record.id, %why, hooks = restrictions.len(), "security-critical plugin held: its restrictions fail closed");
    }

    /// What `record` restricts with: recorded when it last started; for a record from
    /// before restrictions were recorded, derived from the manifest on disk even if its
    /// files no longer verify (it can only add denials, never grant anything).
    fn restrictions_of(&self, record: &PluginRecord) -> Vec<RestrictionHook> {
        if !record.restrictions.is_empty() {
            return record.restrictions.clone();
        }
        match self.read_manifest(record) {
            Ok(manifest) => self.policy.restrictions(
                &record.id,
                manifest
                    .hooks
                    .iter()
                    .map(|hook| (hook.name.as_str(), hook.priority)),
                &record.granted,
            ),
            Err(_) => Vec::new(),
        }
    }

    /// What `manifest`'s version restricts with when granted `granted`, and whether it is
    /// security-critical: the one computation behind what a version runs with and what
    /// its review shows.
    fn restrictions_with(
        &self,
        manifest: &Manifest,
        granted: &BTreeSet<Capability>,
    ) -> (Vec<RestrictionHook>, bool) {
        let restrictions = self.policy.restrictions(
            &manifest.id,
            manifest
                .hooks
                .iter()
                .map(|hook| (hook.name.as_str(), hook.priority)),
            granted,
        );
        let critical = manifest.security_critical || !restrictions.is_empty();
        (restrictions, critical)
    }

    /// What a held `record`'s denying stubs answer: what its active version restricts
    /// with, and what its recently active (retained) versions did
    /// ([`PluginRecord::stub_restrictions`]).
    fn stub_material(&self, record: &PluginRecord) -> Vec<RestrictionHook> {
        let active = self.restrictions_of(record);
        let retained = record.stub_restrictions();
        restriction::union([active.as_slice(), retained.as_slice()])
    }

    fn release_stubs(&self, id: &Identifier) {
        self.services.hooks.remove_provider(&hold_provider(id));
        self.site
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
    }

    /// Make the stubs on the bus match `state`: every plugin meant to be enabled but not
    /// running is held; every other plugin (and every id this site held that is gone) is
    /// not.
    fn reconcile_holds(&self, state: &PluginState) {
        let held: Vec<Identifier> = self
            .site
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect();
        for id in held {
            if !state.plugins.contains_key(&id) {
                self.release_stubs(&id);
            }
        }
        for record in state.plugins.values() {
            match self.held_reason(record) {
                Some(why) => self.register_stubs(record, &why),
                None => self.release_stubs(&record.id),
            }
        }
    }

    /// Plugin ids with a directory under the plugin directory.
    async fn ids_on_disk(&self) -> BTreeSet<Identifier> {
        let mut ids = BTreeSet::new();
        let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await else {
            return ids;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            if entry.file_type().await.is_ok_and(|kind| kind.is_dir())
                && let Some(name) = entry.file_name().to_str()
                && let Ok(id) = Identifier::new(name)
            {
                ids.insert(id);
            }
        }
        ids
    }

    /// [`prepare`](Self::prepare), then probe the prepared version: instantiate it and
    /// make a harmless call with no capabilities under the normal limits. A version that
    /// cannot be instantiated or traps is never swapped in.
    async fn ready(&self, record: &PluginRecord, package: Package) -> Result<Prepared> {
        let prepared = self.prepare(record, package)?;
        // A theme has no code to probe.
        if let Some(compiled) = &prepared.active.invoker.compiled {
            self.services
                .runtime
                .probe(
                    compiled,
                    &record.id,
                    self.services.host.clone(),
                    self.limits,
                )
                .await?;
        }
        Ok(prepared)
    }

    /// Compile `package`'s component and check it against its manifest's `api_version`:
    /// the compiled component (`None` for a theme package, which has none) and the cache
    /// entry to vouch for.
    fn compile_checked(
        &self,
        package: &Package,
        trusted: Option<&CachedArtifact>,
    ) -> Result<(Option<CompiledPlugin>, Option<CachedArtifact>)> {
        if package.manifest.is_theme() {
            return Ok((None, None));
        }
        let (compiled, artifact) = self
            .services
            .runtime
            .compile_cached(package.component(), trusted)?;
        check_interface(&compiled, &package.manifest)?;
        Ok((Some(compiled), artifact))
    }

    /// Verify, unpack and record a package.
    ///
    /// * A new plugin id starts disabled. If the id was installed before (the publisher
    ///   ledger remembers it) and this package is signed by another key, it also needs
    ///   review: an uninstall never sheds the pin.
    /// * An upgrade that changes nothing an administrator must see becomes the active
    ///   version at once, keeping its status (start, then swap) — unless the policy's
    ///   [`InstallGate`] stages or refuses it.
    /// * An upgrade that requests capabilities beyond the grant, declares new hooks,
    ///   routes, permissions or required settings, cannot be started (or fails its start
    ///   probe), is signed by another key than the pinned one (without a valid rotation
    ///   statement), or would suspend an enabled dependent of *another publisher* is
    ///   *staged* for review beside the running version, which keeps running unchanged.
    ///   The result then describes the candidate (`staged: true`, `NeedsReview`).
    /// * Staging is bounded ([`Limits::max_staged_candidates`] per site, the oldest
    ///   evicted; [`Limits::max_staged_per_publisher`] per signing key, refused beyond),
    ///   and so is compiling packages of a key not pinned for the id (a dozen per hour).
    ///
    /// Every hook it subscribes to must be available to plugins and covered by its
    /// requested capabilities ([`crate::hook_policy`]). The version must be higher than
    /// every installed version (no downgrades: see [`activate`](Self::activate); staged
    /// candidates do not count). Nothing signed by a revoked key installs.
    pub async fn install(&self, package: &[u8], policy: &InstallPolicy) -> Result<InstalledPlugin> {
        self.install_recorded(package, policy)
            .await?
            .map_err(|refusal| refusal.error)
    }

    /// [`install`](Self::install), telling a refusal that recorded something apart from any
    /// other error (seventh review X14). An upgrade refused by the site's [`InstallGate`], or
    /// refused because replacing the running version would break its dependents, first resets
    /// the release's soak clock in the ledger (so a refused release never keeps a running clock,
    /// and no attested earlier time counts for it later): that is returned as `Ok(Err(..))`,
    /// and a caller that writes in a transaction must *commit* it (with its own record of the
    /// refusal) and then report the error. Any other failure is `Err` and recorded nothing
    /// that must be kept.
    pub async fn install_recorded(
        &self,
        package: &[u8],
        policy: &InstallPolicy,
    ) -> Result<std::result::Result<InstalledPlugin, InstallRefusal>> {
        self.enforce_probation().await;
        let package = Package::from_archive(package)?;
        self.install_package(package, policy).await
    }

    /// [`install_recorded`](Self::install_recorded) of a parsed package (also how
    /// [`promote_soaked`](Self::promote_soaked) re-decides a soaking candidate: in full,
    /// its wait recomputed from the ledger's soak clock).
    async fn install_package(
        &self,
        package: Package,
        policy: &InstallPolicy,
    ) -> Result<std::result::Result<InstalledPlugin, InstallRefusal>> {
        let id = package.manifest.id.clone();
        let verification = package.verify(&policy.keys_for(&id));
        policy.check(&id, &verification)?;
        self.policy.check(
            &id,
            package.manifest.hooks.iter().map(|hook| hook.name.as_str()),
            &package.manifest.requested(),
        )?;
        {
            let state = self.state.lock().await;
            if let Some(reason) = verification
                .key()
                .and_then(|key| state.revoked_keys.get(&key.to_ascii_lowercase()))
            {
                return Err(Error::access_denied(format!(
                    "plugin `{id}` is signed by a revoked key: {reason}"
                )));
            }
            // One id is one kind of package for ever: a theme never replaces a plugin (which
            // would drop its restrictions without review) and a plugin never replaces a theme.
            self.check_same_kind(&state, &package)?;
            // Compiling is the expensive part of staging: a key not pinned for this id
            // (a candidate from another publisher) may cause only so many per hour.
            if self.pin_doubtful(&id) || foreign_signer(&state, &package, &verification) {
                self.site.charge_compile(verification.key())?;
            }
        }
        // Compiling up front rejects non-components, unsupported imports and a component
        // that does not match its declared api_version before anything is written.
        let (_, artifact) = self.compile_checked(&package, None)?;
        for notice in package.manifest.deprecations() {
            tracing::warn!(plugin = %id, "{notice}");
        }

        let mut state = self.state.lock().await;
        // Checked again under this lock: the first was released to compile, and another install
        // of the same id may have landed meanwhile (thirteenth review D6).
        self.check_same_kind(&state, &package)?;
        let previous = state.plugins.get(&id).cloned();
        let version = package.manifest.version.clone();
        if let Some(previous) = &previous
            && let Some(highest) = previous.installed_versions().last()
            && version <= **highest
        {
            return Err(Error::conflict(format!(
                "plugin `{id}` {highest} is installed; a new version must be higher than every \
                 installed version (to return to an installed version, activate it)"
            )));
        }
        let pinned: Option<Option<String>> = state
            .publishers
            .get(&id)
            .and_then(|ledger| ledger.pinned().map(|key| key.map(str::to_owned)));
        let publisher_change = pinned.as_ref().and_then(|pinned| {
            publisher_change(
                &id,
                pinned.as_deref(),
                verification.key(),
                package.rotation(),
            )
        });
        let publisher_change = self.doubted_change(
            &id,
            pinned.clone().flatten().as_deref(),
            verification.key(),
            publisher_change,
        );
        let (manifest_sha256, component_sha256) = package.digests();
        let contents_sha256 = package.contents_digest();
        let pin_reason = match &pinned {
            None => PinReason::FirstInstall,
            Some(_) => PinReason::Rotation,
        };
        let security_critical = package.manifest.security_critical
            || !self
                .policy
                .restrictions(
                    &id,
                    package
                        .manifest
                        .hooks
                        .iter()
                        .map(|hook| (hook.name.as_str(), hook.priority)),
                    &package.manifest.requested(),
                )
                .is_empty();
        let mut review = InstallReview {
            id: id.clone(),
            version: version.clone(),
            upgrade: previous.is_some(),
            security_critical,
            publisher: verification.key().map(str::to_owned),
            pinned_publisher: pinned.clone().flatten(),
            publisher_change: publisher_change.is_some(),
            added_capabilities: Vec::new(),
            reasons: Vec::new(),
            suspends: Vec::new(),
        };

        let Some(previous) = previous else {
            // A new id, or one installed before and uninstalled since.
            if gate_decision(policy, &review) == InstallDecision::Refuse {
                return Err(refused_by_gate(&id));
            }
            let mut reasons: Vec<String> = publisher_change
                .iter()
                .map(|change| self.change_reason(&id, change))
                .collect();
            if self.unvouched.contains(&id) {
                reasons.push(UNVOUCHED.to_owned());
            }
            let status = if reasons.is_empty() {
                PluginStatus::Disabled
            } else {
                tracing::warn!(plugin = %id, ?reasons, "installed; needs review");
                PluginStatus::NeedsReview
            };
            let candidate = deps::Node {
                version: version.clone(),
                enabled: false,
                dependencies: package.manifest.dependencies.clone(),
            };
            deps::check_replace(&self.graph(&state), &id, candidate)
                .map_err(|problems| deps::to_error(&id, "install", &problems))?;
            let target = self.version_dir(&id, &version);
            self.write_atomically(&id, &package, &target).await?;
            let record = PluginRecord {
                id: id.clone(),
                version,
                status,
                granted: BTreeSet::new(),
                verification,
                manifest_sha256,
                component_sha256,
                artifact,
                previous: None,
                retained: Vec::new(),
                contents_sha256: Some(contents_sha256),
                review_reasons: reasons,
                publisher_change: publisher_change.clone(),
                staged: None,
                restrictions: Vec::new(),
                security_critical,
                hold: None,
                last_enforced: Vec::new(),
                structure_notes: Vec::new(),
                kind: package.manifest.kind,
            };
            let mut next = state.clone();
            next.plugins.insert(id.clone(), record.clone());
            let ledger = next.publishers.entry(id.clone()).or_default();
            if publisher_change.is_none() {
                ledger.pin(record.publisher(), &record.version, pin_reason);
            }
            if let Some(contents) = &record.contents_sha256 {
                ledger.bind(&record.manifest_sha256, contents, record.publisher());
            }
            if let Err(error) = self.persist(&state, &next).await {
                self.remove_unused_dir(&id, &target).await;
                return Err(error);
            }
            *state = next;
            tracing::info!(plugin = %id, version = %record.version, "plugin installed");
            return Ok(Ok(self.describe(&record, package.manifest)));
        };

        // An upgrade: what would the administrator have to see?
        let mut reasons: Vec<String> = Vec::new();
        let requested = package.manifest.requested();
        let covered = Capability::covered(&requested, &previous.granted);
        review.added_capabilities = requested.difference(&covered).cloned().collect();
        let granted: BTreeSet<Capability> = if let Some(change) = &publisher_change {
            reasons.push(self.change_reason(&id, change));
            BTreeSet::new()
        } else {
            reasons.extend(
                review
                    .added_capabilities
                    .iter()
                    .map(|capability| format!("requests capability `{capability}`")),
            );
            match self.read_manifest(&previous) {
                Ok(old) => reasons.extend(
                    widened_surface(&old, &package.manifest)
                        .into_iter()
                        .map(|change| format!("declares {change}")),
                ),
                Err(error) => reasons.push(format!("the running manifest is unreadable: {error}")),
            }
            covered.clone()
        };
        // The restriction set never shrinks without review, whatever the gate says, and
        // the upgrade is security-critical if the old or the new version is.
        let weakening = self.weakening(&previous, &package.manifest, &covered);
        reasons.extend(weakening.reasons());
        review.security_critical |= weakening.critical;
        let (new_restrictions, new_critical) = self.restrictions_with(&package.manifest, &granted);
        let running = previous.status == PluginStatus::Enabled;
        let mut record = PluginRecord {
            id: id.clone(),
            version: version.clone(),
            status: previous.status,
            granted,
            verification: verification.clone(),
            manifest_sha256: manifest_sha256.clone(),
            component_sha256: component_sha256.clone(),
            artifact: artifact.clone(),
            previous: Some(previous.version.clone()),
            retained: previous.retained.clone(),
            contents_sha256: Some(contents_sha256.clone()),
            publisher_change: None,
            staged: None,
            review_reasons: previous.review_reasons.clone(),
            // What the new version restricts with, given its grant: what a review or an
            // enable acknowledgement of it shows (replaced by what it starts with below).
            restrictions: new_restrictions.clone(),
            security_critical: new_critical,
            hold: previous.hold.clone(),
            // A disabled plugin's upgrade keeps what it last enforced (seventh review X15).
            last_enforced: previous.last_enforced.clone(),
            structure_notes: previous.structure_notes.clone(),
            kind: package.manifest.kind,
        };
        record.retained.push(previous.to_retained());
        let mut suspensions = Suspensions::new();
        let mut prepared = None;
        if reasons.is_empty() {
            suspensions = match self.replacement(
                &state,
                &id,
                deps::Node {
                    version: version.clone(),
                    enabled: running,
                    dependencies: package.manifest.dependencies.clone(),
                },
                "install",
            ) {
                Ok(suspensions) => suspensions,
                Err(error) => {
                    self.hold_back(&mut state, &id, &contents_sha256, policy)
                        .await?;
                    return Ok(Err(InstallRefusal { id, version, error }));
                }
            };
            review.suspends = suspensions
                .iter()
                .map(|(dependent, _)| dependent.clone())
                .collect();
            // One publisher's routine upgrade never takes another publisher's plugin down.
            for (dependent, _) in &suspensions {
                let theirs = state
                    .publishers
                    .get(dependent)
                    .and_then(|ledger| ledger.pinned().map(|key| key.map(str::to_owned)))
                    .or_else(|| {
                        state
                            .plugins
                            .get(dependent)
                            .map(|other| other.publisher().map(str::to_owned))
                    })
                    .flatten();
                let same = match (&theirs, verification.key()) {
                    (Some(theirs), Some(ours)) => theirs.eq_ignore_ascii_case(ours),
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    reasons.push(format!(
                        "would suspend `{dependent}`, an enabled plugin of another publisher \
                         that requires the current version"
                    ));
                }
            }
        }
        review.reasons = reasons.clone();
        match gate_decision(policy, &review) {
            InstallDecision::Refuse => {
                self.hold_back(&mut state, &id, &contents_sha256, policy)
                    .await?;
                let error = refused_by_gate(&id);
                return Ok(Err(InstallRefusal { id, version, error }));
            }
            InstallDecision::Stage if reasons.is_empty() => {
                reasons
                    .push("the site's install policy asks for review of this upgrade".to_owned());
            }
            _ => {}
        }
        // Staged rollout: an upgrade that would activate automatically waits until its
        // release is old enough (a soaking candidate is promoted by `promote_soaked`). Its
        // soak clock starts now, when nothing an administrator must see is left (and keeps
        // running while that stays so); any other outcome resets it (`hold_back`).
        let mut soak_until = None;
        let mut soaking = false;
        if reasons.is_empty()
            && let Some(release_age) = &policy.release_age
        {
            let clock = self
                .start_soak(&mut state, &id, &contents_sha256, release_age.now())
                .await?;
            if let Some((why, until)) = release_age.wait(&package, Some(&clock)) {
                reasons.push(why);
                soak_until = until;
                soaking = true;
            }
        }
        if reasons.is_empty() && running {
            match self.ready(&record, package.clone()).await {
                Ok(ready) => prepared = Some(ready),
                Err(error) => {
                    tracing::error!(plugin = %id, %error, "upgrade could not be started; staged for review");
                    reasons.push(format!("the new version could not be started: {error}"));
                }
            }
        }
        if !reasons.is_empty() {
            if !soaking {
                self.hold_back(&mut state, &id, &contents_sha256, policy)
                    .await?;
            }
            let candidate = StagedCandidate {
                version,
                verification,
                manifest_sha256,
                component_sha256,
                contents_sha256,
                artifact,
                publisher_change,
                reasons,
                retained: false,
                staged_at: unix_now(),
                removes: weakening.removed.clone(),
                drops_security_critical: weakening.drops_security_critical,
                soak_until,
            };
            return self
                .stage(&mut state, &previous, candidate, Some(&package))
                .await
                .map(Ok);
        }

        // Activate the new version: start (already prepared and probed), then swap.
        let dropped_candidate = previous
            .staged
            .clone()
            .filter(|staged| staged.version <= version || staged.retained);
        record.staged = previous
            .staged
            .clone()
            .filter(|staged| dropped_candidate.as_ref() != Some(staged));
        let target = self.version_dir(&id, &version);
        self.write_atomically(&id, &package, &target).await?;
        let pruned = prune(&mut record, self.retain);
        if let Some(ready) = &prepared {
            record.restrictions = ready.restrictions.clone();
            record.security_critical = ready.security_critical;
            record.artifact = ready.artifact.clone().or(record.artifact);
        }
        let mut next = state.clone();
        next.plugins.insert(id.clone(), record.clone());
        suspend(&mut next, &suspensions);
        // A candidate this version supersedes starts afresh if it is ever offered again.
        if let Some(dropped) = &dropped_candidate {
            next.reset_soak(&id, &dropped.contents_sha256, false);
        }
        let ledger = next.publishers.entry(id.clone()).or_default();
        ledger.pin(record.publisher(), &record.version, pin_reason);
        ledger.bind(&manifest_sha256, &contents_sha256, record.publisher());
        let committed = match prepared {
            Some(ready) => {
                self.start_probation(&id, &ready, &previous);
                let committed = self.commit(&id, ready);
                match committed {
                    Ok(committed) => Some(committed),
                    Err(error) => {
                        self.remove_unused_dir(&id, &target).await;
                        return Err(error);
                    }
                }
            }
            None => None,
        };
        if let Err(error) = self.persist(&state, &next).await {
            if let Some(committed) = committed {
                self.revert(committed);
            }
            self.remove_unused_dir(&id, &target).await;
            return Err(error);
        }
        self.hold_suspended(&next, &suspensions);
        *state = next;
        self.discard(&state, &id, &pruned).await;
        if let Some(dropped) = dropped_candidate {
            self.discard_candidate(&state, &id, &dropped).await;
        }
        tracing::info!(plugin = %id, version = %record.version, "plugin installed");
        Ok(Ok(self.describe(&record, package.manifest)))
    }

    /// The soak clock of `contents` (a release of `id`), started at `now` (recorded in the
    /// ledger) unless it runs: the release is eligible for automatic activation now.
    async fn start_soak(
        &self,
        state: &mut PluginState,
        id: &Identifier,
        contents: &str,
        now: u64,
    ) -> Result<crate::state::SoakClock> {
        let mut next = state.clone();
        let clock = next.start_soak(id, contents, now);
        if next.soak_clocks != state.soak_clocks {
            self.persist(state, &next).await?;
            *state = next;
        }
        Ok(clock)
    }

    /// Reset the soak clock of `contents` (a release of `id`) in the ledger: it is not
    /// eligible for automatic activation (it needs review, or was refused). Under a minimum
    /// release age a release without a clock is marked too, so no attested earlier time
    /// counts for it later.
    async fn hold_back(
        &self,
        state: &mut PluginState,
        id: &Identifier,
        contents: &str,
        policy: &InstallPolicy,
    ) -> Result<()> {
        let mut next = state.clone();
        if next.reset_soak(id, contents, policy.release_age.is_some()) {
            self.persist(state, &next).await?;
            *state = next;
        }
        Ok(())
    }

    /// Put `prepared` (about to replace `previous`'s running version) on probation: if it
    /// traps or times out [`Limits::probation_faults`] times within [`Limits::probation`],
    /// the running version it replaces is swapped back in at once — when that one
    /// restricts at least as much — and [`enforce_probation`](Self::enforce_probation)
    /// makes it permanent and stages the failed version for review.
    fn start_probation(&self, id: &Identifier, prepared: &Prepared, previous: &PluginRecord) {
        if self.limits.probation.is_zero() || self.limits.probation_faults == 0 {
            return;
        }
        let slot = self
            .slots
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.clone())
            .or_default()
            .clone();
        let Some(running) = slot.current() else {
            return;
        };
        let version = prepared.active.manifest.version.clone();
        if running.manifest.version == version {
            return;
        }
        // Restored only if it restricts at least what the new version does, and what the new
        // version closes of the site would stay closed.
        let revertible =
            restriction::removed(&prepared.restrictions, &self.restrictions_of(previous))
                .is_empty()
                && !restriction::opens_site(&prepared.active.manifest, &running.manifest);
        let probation = Arc::new(Probation::new(
            version,
            running.manifest.version.clone(),
            revertible.then_some(running),
            Arc::downgrade(&slot),
            self.site.now() + self.limits.probation,
            self.limits.probation_faults,
        ));
        if prepared
            .active
            .invoker
            .probation
            .set(probation.clone())
            .is_ok()
        {
            self.probations
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id.clone(), probation);
        }
    }

    /// Whether a version failed its probation in this process and that is not recorded yet
    /// ([`enforce_probation`](Self::enforce_probation)): kept until it is, however long ago
    /// the probation began (ninth review Z3).
    pub fn probation_tripped(&self) -> bool {
        self.probations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|probation| probation.tripped())
    }

    /// Woken whenever a version fails its probation in this process (ninth review Z3).
    pub fn probation_signal(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.site.probation_tripped)
    }

    /// Make every failed probation permanent: the version it replaced becomes the active
    /// one again (it was swapped back in the moment the probation failed) and the failed
    /// version is staged for review with the reason; if the replaced version restricts
    /// less, nothing is restored and the plugin is held (its restrictions deny) until an
    /// administrator decides. Runs before every lifecycle operation (never from a listing:
    /// it writes, so the kernel runs it under its authority gate; eighth review Y11), and
    /// from the kernel's plugin maintenance. Returns what happened, for the administrators.
    pub async fn enforce_probation(&self) -> Vec<ProbationEvent> {
        let failed = self.tripped_probations();
        if failed.is_empty() {
            return Vec::new();
        }
        self.enforce_failed(&failed).await
    }

    /// The versions that failed their probation in this process and are not recorded yet.
    pub fn tripped_probations(&self) -> Vec<FailedProbation> {
        let mut probations = self
            .probations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        probations.retain(|_, probation| probation.is_pending(self.site.now()));
        probations
            .iter()
            .filter(|(_, probation)| probation.tripped())
            .map(|(id, probation)| FailedProbation {
                id: id.clone(),
                version: probation.version.clone(),
                previous_version: probation.previous_version.clone(),
                revertible: probation.previous.is_some(),
                faults: probation.faults.load(std::sync::atomic::Ordering::SeqCst),
            })
            .collect()
    }

    /// Make `failed` permanent, as [`enforce_probation`](Self::enforce_probation) does, also
    /// when this manager was opened after the failure was seen (ninth review Z3: another
    /// instance's change reopened it). A failure whose version is no longer the active one
    /// is already handled and is skipped.
    pub async fn enforce_failed(&self, failed: &[FailedProbation]) -> Vec<ProbationEvent> {
        if failed.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut state = self.state.lock().await;
        for probation in failed {
            let id = probation.id.clone();
            {
                let mut probations = self
                    .probations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if probations
                    .get(&id)
                    .is_some_and(|kept| kept.version == probation.version)
                {
                    probations.remove(&id);
                }
            }
            let Some(record) = state.plugins.get(&id).cloned() else {
                continue;
            };
            if record.version != probation.version {
                continue;
            }
            let faults = probation.faults;
            let why = format!(
                "version {} failed its probation ({faults} traps or timeouts within {} s of \
                 activation)",
                probation.version,
                self.limits.probation.as_secs()
            );
            let mut event = ProbationEvent {
                id: id.clone(),
                version: probation.version.clone(),
                faults,
                rolled_back_to: None,
                staged: false,
                detail: why.clone(),
            };
            let restored = if probation.revertible {
                self.activate_locked(
                    &mut state,
                    &id,
                    &probation.previous_version,
                    Activation::Probation,
                )
                .await
            } else {
                Err(Error::conflict(
                    "the version it replaced restricts less; not restored",
                ))
            };
            match restored {
                Ok(_) => {
                    event.rolled_back_to = Some(probation.previous_version.clone());
                    let failed = state.plugins.get(&id).cloned().and_then(|record| {
                        record
                            .retained
                            .iter()
                            .find(|kept| kept.version == probation.version)
                            .cloned()
                            .map(|kept| (record, kept))
                    });
                    if let Some((record, kept)) = failed {
                        let candidate = StagedCandidate {
                            version: kept.version.clone(),
                            verification: kept.verification.clone(),
                            manifest_sha256: kept.manifest_sha256.clone(),
                            component_sha256: kept.component_sha256.clone(),
                            contents_sha256: kept.contents_sha256.clone().unwrap_or_else(|| {
                                format!("{}:{}", kept.manifest_sha256, kept.component_sha256)
                            }),
                            artifact: kept.artifact.clone(),
                            publisher_change: None,
                            reasons: vec![format!(
                                "{why}; rolled back to {}",
                                probation.previous_version
                            )],
                            retained: true,
                            staged_at: unix_now(),
                            removes: Vec::new(),
                            drops_security_critical: false,
                            soak_until: None,
                        };
                        match self.stage(&mut state, &record, candidate, None).await {
                            Ok(_) => event.staged = true,
                            Err(error) => {
                                tracing::error!(plugin = %id, %error, "could not stage the version that failed its probation");
                            }
                        }
                    }
                }
                Err(error) => {
                    event.detail = format!("{why}; not rolled back ({error}): held");
                    let mut next = state.clone();
                    if let Some(saved) = next.plugins.get_mut(&id) {
                        saved.hold = Some(event.detail.clone());
                        if !saved.review_reasons.contains(&event.detail) {
                            saved.review_reasons.push(event.detail.clone());
                        }
                    }
                    if let Err(error) = self.persist(&state, &next).await {
                        tracing::error!(plugin = %id, %error, "could not record the hold");
                    }
                    *state = next;
                    if let Some(saved) = state.plugins.get(&id) {
                        self.not_running_because(&id, event.detail.clone());
                        self.hold(saved, &event.detail);
                    }
                }
            }
            tracing::error!(plugin = %id, detail = %event.detail, "probation failed");
            events.push(event);
        }
        events
    }

    /// Hold the dependents a version change suspended (stubs first, then stop).
    fn hold_suspended(&self, state: &PluginState, suspensions: &Suspensions) {
        for (dependent, reason) in suspensions {
            if let Some(record) = state.plugins.get(dependent) {
                self.hold(record, reason);
            }
        }
    }

    /// Keep `candidate` beside the running version for review (see [`install`]). A
    /// candidate signed by the pinned key is never displaced by one that is not. Bounded:
    /// at most [`Limits::max_staged_per_publisher`] candidates per signing key (refused
    /// beyond) and [`Limits::max_staged_candidates`] per site (the oldest upload is
    /// evicted to make room; refused when nothing can be).
    ///
    /// [`install`]: Self::install
    async fn stage(
        &self,
        state: &mut PluginState,
        record: &PluginRecord,
        candidate: StagedCandidate,
        package: Option<&Package>,
    ) -> Result<InstalledPlugin> {
        let id = &record.id;
        if let Some(existing) = &record.staged
            && existing.publisher_change.is_none()
            && candidate.publisher_change.is_some()
        {
            return Err(Error::conflict(format!(
                "version {} of plugin `{id}` from its own publisher awaits review; a package \
                 signed by another key cannot replace it",
                existing.version
            )));
        }
        // Staging hygiene: what else is staged (uploads only; this id's own candidate is
        // being replaced).
        let others: Vec<(Identifier, StagedCandidate)> = state
            .plugins
            .values()
            .filter(|other| &other.id != id)
            .filter_map(|other| {
                other
                    .staged
                    .clone()
                    .filter(|staged| !staged.retained)
                    .map(|staged| (other.id.clone(), staged))
            })
            .collect();
        let mut evicted = None;
        if !candidate.retained {
            let signer = candidate.verification.key().map(str::to_ascii_lowercase);
            let same_signer = others
                .iter()
                .filter(|(_, staged)| {
                    staged.verification.key().map(str::to_ascii_lowercase) == signer
                })
                .count();
            if same_signer >= self.limits.max_staged_per_publisher {
                return Err(Error::conflict(format!(
                    "{same_signer} candidates signed by this key already await review; review \
                     or reject them first"
                )));
            }
            if others.len() >= self.limits.max_staged_candidates {
                evicted = others
                    .iter()
                    .min_by_key(|(_, staged)| staged.staged_at)
                    .cloned();
                if evicted.is_none() {
                    return Err(Error::conflict("too many candidates await review"));
                }
            }
        }
        let dir = self.staged_dir(id, &candidate);
        // The same release staged again (offered again, or re-decided by promotion): its
        // files are already in place.
        let again = record.staged.as_ref().is_some_and(|existing| {
            existing
                .contents_sha256
                .eq_ignore_ascii_case(&candidate.contents_sha256)
                && self.staged_dir(id, existing) == dir
        });
        let mut candidate = candidate;
        if let Some(existing) = record.staged.as_ref().filter(|_| again) {
            candidate.staged_at = existing.staged_at;
        }
        let written = match package {
            Some(package) if !again => {
                self.write_atomically(id, package, &dir).await?;
                true
            }
            _ => false,
        };
        let mut next = state.clone();
        if let Some(saved) = next.plugins.get_mut(id) {
            saved.staged = Some(candidate.clone());
        }
        // A superseded or evicted candidate starts its soak afresh if offered again.
        if let Some(replaced) = record.staged.as_ref().filter(|_| !again) {
            next.reset_soak(id, &replaced.contents_sha256, false);
        }
        if let Some((other, staged)) = &evicted
            && let Some(saved) = next.plugins.get_mut(other)
        {
            saved.staged = None;
            next.reset_soak(other, &staged.contents_sha256, false);
        }
        if let Err(error) = self.persist(state, &next).await {
            if written {
                self.remove_unused_dir(id, &dir).await;
            }
            return Err(error);
        }
        *state = next;
        if let Some(replaced) = &record.staged
            && self.staged_dir(id, replaced) != dir
        {
            self.discard_candidate(state, id, replaced).await;
        }
        if let Some((other, staged)) = &evicted {
            tracing::warn!(plugin = %other, version = %staged.version, "oldest staged candidate evicted (staging limit)");
            self.discard_candidate(state, other, staged).await;
        }
        tracing::warn!(
            plugin = %id,
            version = %candidate.version,
            reasons = %candidate.reasons.join("; "),
            "candidate staged for review; the running version is unchanged"
        );
        let manifest = self.read_manifest_at(&dir)?;
        Ok(self.describe_candidate(id, &candidate, manifest))
    }

    /// Make the staged candidate `version` of plugin `id` the active, enabled version with
    /// `granted` (all of what it requests), after an administrator reviewed it:
    /// `consent_sha256` must be the candidate's ([`CandidateSummary::consent_sha256`],
    /// [`PluginReview::consent_sha256`]). Start, then swap: if it cannot be started (or
    /// fails its start probe) the running version keeps running and the candidate stays
    /// staged. Its signer must still be trusted and not revoked. Approving a version
    /// signed by another key pins that key (it inherits nothing: the grant is what the
    /// administrator gives here).
    pub async fn approve(
        &self,
        id: &Identifier,
        version: &semver::Version,
        granted: BTreeSet<Capability>,
        consent_sha256: &str,
    ) -> Result<InstalledPlugin> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        let staged = record
            .staged
            .clone()
            .filter(|staged| &staged.version == version)
            .ok_or_else(|| {
                Error::not_found(format!("staged version {version} of plugin `{id}`"))
            })?;
        if !consent_sha256
            .trim()
            .eq_ignore_ascii_case(&staged.consent_sha256(id))
        {
            return Err(Error::conflict(format!(
                "plugin `{id}` {version} changed since it was reviewed; review it again"
            )));
        }
        self.check_signer(
            &state,
            id,
            &staged.verification,
            Some(&staged.contents_sha256),
        )?;
        if !staged.retained
            && record
                .installed_versions()
                .last()
                .is_some_and(|highest| **highest >= staged.version)
        {
            return Err(Error::conflict(format!(
                "a newer version of plugin `{id}` was installed since {version} was staged; \
                 reject the candidate"
            )));
        }
        let dir = self.staged_dir(id, &staged);
        let package = self.load_from(
            &dir,
            id,
            &staged.version,
            &staged.manifest_sha256,
            &staged.component_sha256,
            Some(&staged.contents_sha256),
        )?;
        check_grant(&package.manifest, &granted)?;
        // The approval covers what the review listed: if activating it now would remove
        // more from the running version than that, it must be reviewed again.
        let weakening = self.weakening(&record, &package.manifest, &granted);
        let listed: BTreeSet<&str> = staged.removes.iter().map(|r| r.hook.as_str()).collect();
        let unlisted: Vec<String> = weakening
            .removed
            .iter()
            .filter(|removed| !listed.contains(removed.hook.as_str()))
            .map(|removed| removed.hook.clone())
            .collect();
        if !unlisted.is_empty()
            || (weakening.drops_security_critical && !staged.drops_security_critical)
        {
            return Err(Error::conflict(format!(
                "plugin `{id}` {version} would now remove restrictions its review did not list \
                 ({}); reject it and review it again",
                if unlisted.is_empty() {
                    "its security-critical declaration".to_owned()
                } else {
                    unlisted.join(", ")
                }
            )));
        }
        config::check_required(&*self.services.host, &package.manifest).await?;
        let mut retained = record.retained.clone();
        retained.retain(|kept| kept.version != staged.version);
        retained.push(record.to_retained());
        retained.sort_by(|a, b| a.version.cmp(&b.version));
        let mut next_record = PluginRecord {
            id: id.clone(),
            version: staged.version.clone(),
            status: PluginStatus::Enabled,
            granted,
            verification: staged.verification.clone(),
            manifest_sha256: staged.manifest_sha256.clone(),
            component_sha256: staged.component_sha256.clone(),
            artifact: staged.artifact.clone(),
            previous: Some(record.version.clone()),
            retained,
            contents_sha256: Some(staged.contents_sha256.clone()),
            publisher_change: None,
            staged: None,
            review_reasons: Vec::new(),
            restrictions: Vec::new(),
            security_critical: false,
            hold: None,
            // It runs now, with what the approval acknowledged.
            last_enforced: Vec::new(),
            structure_notes: Vec::new(),
            kind: Self::kind_of(&record, &package)?,
        };
        let suspensions = self.replacement(
            &state,
            id,
            deps::Node {
                version: staged.version.clone(),
                enabled: true,
                dependencies: package.manifest.dependencies.clone(),
            },
            "approve",
        )?;
        let manifest = package.manifest.clone();
        let prepared = self.ready(&next_record, package).await?;
        next_record.artifact = prepared.artifact.clone().or(next_record.artifact);
        next_record.restrictions = prepared.restrictions.clone();
        next_record.security_critical = prepared.security_critical;
        let target = self.version_dir(id, &staged.version);
        if !staged.retained {
            self.move_into_place(id, &dir, &target).await?;
        }
        let pruned = prune(&mut next_record, self.retain);
        let mut next = state.clone();
        next.plugins.insert(id.clone(), next_record.clone());
        suspend(&mut next, &suspensions);
        let ledger = next.publishers.entry(id.clone()).or_default();
        ledger.pin(
            next_record.publisher(),
            &next_record.version,
            PinReason::Approved,
        );
        ledger.bind(
            &next_record.manifest_sha256,
            &staged.contents_sha256,
            next_record.publisher(),
        );
        if record.status == PluginStatus::Enabled {
            self.start_probation(id, &prepared, &record);
        }
        let committed = self.commit(id, prepared);
        let saved = match committed {
            Ok(committed) => match self.persist(&state, &next).await {
                Ok(()) => Ok(()),
                Err(error) => {
                    self.revert(committed);
                    Err(error)
                }
            },
            Err(error) => Err(error),
        };
        if let Err(error) = saved {
            if !staged.retained
                && let Err(back) = tokio::fs::rename(&target, &dir).await
            {
                tracing::error!(plugin = %id, %back, "could not move the candidate back");
            }
            return Err(error);
        }
        self.release_stubs(id);
        self.running_again(id);
        self.hold_suspended(&next, &suspensions);
        *state = next;
        self.discard(&state, id, &pruned).await;
        tracing::info!(plugin = %id, version = %version, from = %record.version, "staged version approved");
        Ok(self.describe(&next_record, manifest))
    }

    /// Drop the staged candidate of plugin `id` without a trace in its version history
    /// (a candidate from a new upload is deleted; a staged retained version stays
    /// installed as it was).
    pub async fn reject(&self, id: &Identifier) -> Result<()> {
        let mut state = self.state.lock().await;
        let staged = state
            .plugins
            .get(id)
            .and_then(|record| record.staged.clone())
            .ok_or_else(|| Error::not_found(format!("staged candidate of plugin `{id}`")))?;
        let mut next = state.clone();
        if let Some(record) = next.plugins.get_mut(id) {
            record.staged = None;
            // The structure notes stay (eighth review Y10): they concern what would restrict
            // once run, and the same release can be staged again at once, so only running it
            // (an approval or an enable, which list them for acknowledgement) clears them.
        }
        // Offered again, it starts its soak afresh.
        next.reset_soak(id, &staged.contents_sha256, false);
        self.persist(&state, &next).await?;
        *state = next;
        self.discard_candidate(&state, id, &staged).await;
        tracing::info!(plugin = %id, version = %staged.version, "staged candidate rejected");
        Ok(())
    }

    /// Grant capabilities and start the plugin. `granted` must be a subset of what the
    /// manifest requests, and must include all of it: a plugin whose required
    /// capabilities are not all granted does not start. Every dependency must be
    /// installed, enabled and in range, and every required setting must have a value.
    /// Start, then swap: if the plugin cannot be started, whatever ran before keeps
    /// running. Enabling a version signed by another key than the pinned one pins it.
    ///
    /// Deprecated in favour of [`enable_reviewed`](Self::enable_reviewed), which also
    /// proves that what the administrator reviewed is what is being enabled.
    pub async fn enable(&self, id: &Identifier, granted: BTreeSet<Capability>) -> Result<()> {
        self.enable_checked(id, granted, None).await
    }

    /// [`enable`](Self::enable), refused (conflict) unless `reviewed` names what the
    /// administrator reviewed:
    ///
    /// * the consent digest ([`InstalledPlugin::consent_sha256`],
    ///   [`PluginReview::consent_sha256`]), which covers the whole package and its signer;
    ///   or, for compatibility,
    /// * the manifest digest, accepted only while it unambiguously names the installed
    ///   contents and signer: refused once the same manifest was ever installed with
    ///   other contents (a component, asset or SBOM) or another signer.
    pub async fn enable_reviewed(
        &self,
        id: &Identifier,
        granted: BTreeSet<Capability>,
        reviewed: &str,
    ) -> Result<()> {
        self.enable_checked(id, granted, Some(reviewed)).await
    }

    async fn enable_checked(
        &self,
        id: &Identifier,
        granted: BTreeSet<Capability>,
        reviewed: Option<&str>,
    ) -> Result<()> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        let mut record = state
            .plugins
            .get(id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        if let Some(reviewed) = reviewed {
            let reviewed = reviewed.trim();
            let consent = reviewed.eq_ignore_ascii_case(&record.consent_sha256());
            let manifest_only = reviewed.eq_ignore_ascii_case(&record.manifest_sha256)
                && state.publishers.get(id).is_some_and(|ledger| {
                    ledger.manifest_covers(
                        &record.manifest_sha256,
                        record.contents_sha256.as_deref().unwrap_or_default(),
                        record.publisher(),
                    )
                });
            if manifest_only && !consent {
                tracing::warn!(plugin = %id, "enabled with a manifest digest (deprecated): name the consent digest instead");
            }
            if !consent && !manifest_only {
                return Err(Error::conflict(format!(
                    "plugin `{id}` changed since it was reviewed (consent digest {} is \
                     installed); review it again",
                    record.consent_sha256()
                )));
            }
        }
        self.check_signer(
            &state,
            id,
            &record.verification,
            record.contents_sha256.as_deref(),
        )?;
        let package = self.load_package(&record)?;
        let manifest = package.manifest.clone();
        check_grant(&manifest, &granted)?;
        deps::check_enable(&self.graph(&state), id)
            .map_err(|problems| deps::to_error(id, "enable", &problems))?;
        config::check_required(&*self.services.host, &manifest).await?;
        for notice in manifest.deprecations() {
            tracing::warn!(plugin = %id, "{notice}");
        }
        let repin = record.publisher_change.is_some();
        record.granted = granted;
        record.status = PluginStatus::Enabled;
        record.publisher_change = None;
        record.review_reasons.clear();
        record.hold = None;
        // In force again: what it runs with is what the enable acknowledged.
        record.last_enforced.clear();
        record.structure_notes.clear();
        let prepared = self.ready(&record, package).await?;
        record.artifact = prepared.artifact.clone().or(record.artifact);
        record.restrictions = prepared.restrictions.clone();
        record.security_critical = prepared.security_critical;
        let mut next = state.clone();
        next.plugins.insert(id.clone(), record.clone());
        if repin {
            next.publishers.entry(id.clone()).or_default().pin(
                record.publisher(),
                &record.version,
                PinReason::Approved,
            );
        }
        let committed = self.commit(id, prepared)?;
        if let Err(error) = self.persist(&state, &next).await {
            self.revert(committed);
            return Err(error);
        }
        self.release_stubs(id);
        self.running_again(id);
        *state = next;
        tracing::info!(plugin = %id, "plugin enabled");
        Ok(())
    }

    /// Stop the plugin and remove its hooks and permissions. Grants are kept. Refused
    /// while enabled plugins depend on it (the error lists them).
    pub async fn disable(&self, id: &Identifier) -> Result<()> {
        self.disable_checked(id, None).await
    }

    /// [`disable`](Self::disable), refused (conflict) unless `confirmed` is exactly what
    /// [`disable_confirmation`](Self::disable_confirmation) shows now: the version, its
    /// consent digest (contents and signer) and, item for item, the restrictions disabling
    /// removes. A confirmation given for another version or other contents never disables
    /// what runs now.
    pub async fn disable_confirmed(
        &self,
        id: &Identifier,
        confirmed: &DisableConfirmation,
    ) -> Result<()> {
        self.disable_checked(id, Some(confirmed)).await
    }

    async fn disable_checked(
        &self,
        id: &Identifier,
        confirmed: Option<&DisableConfirmation>,
    ) -> Result<()> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        let Some(record) = state.plugins.get(id) else {
            return Err(Error::not_found(format!("plugin `{id}`")));
        };
        if let Some(confirmed) = confirmed {
            self.check_confirmation(record, confirmed)?;
        }
        deps::check_stop(&self.graph(&state), id)
            .map_err(|problems| deps::to_error(id, "disable", &problems))?;
        // What is in force now stays the measure of what running it again removes, whatever
        // versions are installed or dropped by retention meanwhile (seventh review X15).
        let enforced = record.in_force().then(|| self.stub_material(record));
        let mut next = state.clone();
        if let Some(record) = next.plugins.get_mut(id) {
            if let Some(enforced) = enforced {
                record.last_enforced = enforced;
            }
            record.status = PluginStatus::Disabled;
            record.hold = None;
        }
        // Save first: if saving fails, the plugin keeps running as its state says.
        self.persist(&state, &next).await?;
        // An explicit administrator decision: its restrictions (and stubs) go with it.
        self.stop(id);
        self.release_stubs(id);
        self.running_again(id);
        *state = next;
        tracing::info!(plugin = %id, "plugin disabled");
        Ok(())
    }

    /// Disable, forget and delete the plugin's files (every installed version and a
    /// staged candidate). Its key/value data and configuration belong to the host
    /// services and are not touched here, and its publisher pin stays in the ledger.
    /// Refused while enabled plugins depend on it (the error lists them).
    pub async fn uninstall(&self, id: &Identifier) -> Result<()> {
        self.uninstall_checked(id, None).await
    }

    /// [`uninstall`](Self::uninstall), refused (conflict) unless `confirmed` is exactly
    /// what [`disable_confirmation`](Self::disable_confirmation) shows now.
    pub async fn uninstall_confirmed(
        &self,
        id: &Identifier,
        confirmed: &DisableConfirmation,
    ) -> Result<()> {
        self.uninstall_checked(id, Some(confirmed)).await
    }

    /// What an administrator must confirm, item for item, before disabling or uninstalling
    /// plugin `id`: the version and consent digest it runs now and the restrictions that
    /// go with it (its denying stubs' material: what it and its recent versions restrict).
    pub async fn disable_confirmation(&self, id: &Identifier) -> Result<DisableConfirmation> {
        let state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        Ok(self.confirmation_of(record))
    }

    fn confirmation_of(&self, record: &PluginRecord) -> DisableConfirmation {
        DisableConfirmation {
            version: record.version.clone(),
            consent_sha256: record.consent_sha256(),
            restrictions: restriction::names(&self.stub_material(record)),
        }
    }

    fn check_confirmation(
        &self,
        record: &PluginRecord,
        confirmed: &DisableConfirmation,
    ) -> Result<()> {
        let now = self.confirmation_of(record);
        let listed: BTreeSet<&str> = confirmed.restrictions.iter().map(String::as_str).collect();
        let current: BTreeSet<&str> = now.restrictions.iter().map(String::as_str).collect();
        if now.version != confirmed.version
            || !now
                .consent_sha256
                .eq_ignore_ascii_case(confirmed.consent_sha256.trim())
            || listed != current
            || confirmed.restrictions.len() != now.restrictions.len()
        {
            return Err(Error::conflict(format!(
                "plugin `{}` changed since the confirmation was shown (now {} with consent \
                 digest {}, removing: {}); confirm again",
                record.id,
                now.version,
                now.consent_sha256,
                if now.restrictions.is_empty() {
                    "no restrictions".to_owned()
                } else {
                    now.restrictions.join(", ")
                }
            )));
        }
        Ok(())
    }

    async fn uninstall_checked(
        &self,
        id: &Identifier,
        confirmed: Option<&DisableConfirmation>,
    ) -> Result<()> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let Some(record) = next.plugins.remove(id) else {
            return Err(Error::not_found(format!("plugin `{id}`")));
        };
        if let Some(confirmed) = confirmed {
            self.check_confirmation(&record, confirmed)?;
        }
        deps::check_stop(&self.graph(&state), id)
            .map_err(|problems| deps::to_error(id, "uninstall", &problems))?;
        self.persist(&state, &next).await?;
        // An explicit administrator decision: its restrictions (and stubs) go with it.
        self.stop(id);
        self.release_stubs(id);
        self.running_again(id);
        *state = next;
        // Another instance sharing the directory may have installed it again meanwhile.
        if !self.installed_in_shared_state(id).await {
            if let Err(error) = tokio::fs::remove_dir_all(self.dir.join(id.as_str())).await {
                tracing::warn!(plugin = %id, %error, "could not remove plugin files");
            }
        } else {
            tracing::warn!(plugin = %id, "plugin is installed again in the shared state (or the state cannot be read); files kept");
        }
        let mut versions = record.retained.clone();
        versions.push(record.to_retained());
        self.forget_artifacts(&state, &versions);
        if let Some(staged) = &record.staged {
            self.forget_artifacts(&state, &[staged_as_retained(staged)]);
        }
        tracing::info!(plugin = %id, "plugin uninstalled");
        Ok(())
    }

    /// Why plugin `record` may not be recovered now (`None`: it may): recovery is for an
    /// incident, so the plugin must be held (meant to run, not running) and the signer of
    /// its active version refused (revoked, or no longer trusted). Anything else is an
    /// activation, which stages what an administrator must see.
    fn recovery_refused(&self, state: &PluginState, record: &PluginRecord) -> Option<String> {
        let id = &record.id;
        if self.held_reason(record).is_none() {
            return Some(format!(
                "plugin `{id}` is not held: recovery is only for a held plugin whose signer is \
                 revoked or no longer trusted (to run another version, activate it)"
            ));
        }
        if self
            .signer_problem(
                state,
                id,
                &record.verification,
                record.contents_sha256.as_deref(),
            )
            .is_none()
        {
            return Some(format!(
                "the signer of plugin `{id}` {} is neither revoked nor untrusted: recovery is \
                 only for an incident (to run another version, activate it)",
                record.version
            ));
        }
        None
    }

    /// What recovering installed `version` of `record` runs, and what it removes: the one
    /// computation behind both [`recoverable_versions`](Self::recoverable_versions) and
    /// [`recover_version`](Self::recover_version).
    fn recovery_plan(
        &self,
        record: &PluginRecord,
        version: &semver::Version,
    ) -> Result<RecoveryPlan> {
        let id = &record.id;
        let (verification, contents, granted) = if &record.version == version {
            (
                record.verification.clone(),
                record.contents_sha256.clone(),
                record.granted.clone(),
            )
        } else {
            let kept = record
                .retained
                .iter()
                .find(|kept| &kept.version == version)
                .ok_or_else(|| Error::not_found(format!("version {version} of plugin `{id}`")))?;
            (
                kept.verification.clone(),
                kept.contents_sha256.clone(),
                kept.granted.clone(),
            )
        };
        let contents = contents
            .filter(|contents| !contents.contains(':'))
            .ok_or_else(|| {
                Error::conflict(format!(
                    "version {version} of plugin `{id}` was installed before contents digests \
                     were recorded and cannot be recovered by digest"
                ))
            })?;
        if let Verification::Invalid { reason } = &verification {
            return Err(Error::access_denied(format!(
                "version {version} of plugin `{id}` has an invalid signature: {reason}"
            )));
        }
        let manifest = self.read_manifest_at(&self.version_dir(id, version))?;
        let (own, _) = self.restrictions_with(&manifest, &granted);
        let mut removed = restriction::removed(&self.stub_material(record), &own);
        // A version whose manifest cannot be read may have closed something of the site.
        let opens = self.read_manifest(record).map_or_else(
            |_| !manifest.capabilities.contains(&Capability::SiteGate),
            |current| restriction::opens_site(&current, &manifest),
        );
        removed.extend(opens.then(restriction::site_gate));
        Ok(RecoveryPlan {
            verification,
            contents,
            restrictions: restriction::names(&own),
            removed: restriction::names(&removed),
        })
    }

    /// The installed versions of plugin `id` an administrator may run again by an itemised
    /// decision ([`recover_version`](Self::recover_version)): empty unless the plugin is
    /// held and the signer of its active version is revoked or no longer trusted (the
    /// incident recovery is for). Each with its recorded contents digest, its restrictions
    /// and exactly what recovering it removes, as the decision computes them.
    pub async fn recoverable_versions(&self, id: &Identifier) -> Result<Vec<RecoverableVersion>> {
        self.enforce_probation().await;
        let state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        if self.recovery_refused(&state, record).is_some() {
            return Ok(Vec::new());
        }
        let mut versions: Vec<&semver::Version> = record.installed_versions();
        versions.sort();
        Ok(versions
            .into_iter()
            .filter_map(|version| {
                let plan = self.recovery_plan(record, version).ok()?;
                Some(RecoverableVersion {
                    version: version.clone(),
                    current: version == &record.version,
                    signer_refused: self.signer_problem_of(&state, id, &plan.verification),
                    signer: plan.verification.key().map(str::to_owned),
                    contents_sha256: plan.contents,
                    restrictions: plan.restrictions,
                    removes: plan.removed,
                })
            })
            .collect())
    }

    /// Recovery after a bad release whose signer was then revoked: run installed `version`
    /// of plugin `id` again — named by its recorded contents digest — despite its revoked
    /// (or no longer trusted) signer. An administrator's itemised decision: the digest must
    /// be the one recorded at install ([`InstalledVersion::contents_sha256`]), and
    /// `accept_removed` must list exactly the restrictions the plugin's recent versions
    /// supplied that this one does not. The decision is recorded in the ledger (an
    /// exemption for exactly those contents: they keep running across restarts and a
    /// later revocation of the same key); nothing else the key signed runs, installs or is
    /// approved. The kernel writes the returned record to its audit log.
    ///
    /// The other ways out of a held plugin stay: keep it held (its restrictions deny), or
    /// disable it with an itemised confirmation ([`disable_confirmed`](Self::disable_confirmed)).
    pub async fn recover_version(
        &self,
        id: &Identifier,
        decision: &RecoveryDecision,
    ) -> Result<RecoveryRecord> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        if let Some(refused) = self.recovery_refused(&state, &record) {
            return Err(Error::conflict(refused));
        }
        let RecoveryPlan {
            verification,
            contents,
            removed,
            ..
        } = self.recovery_plan(&record, &decision.version)?;
        if !contents.eq_ignore_ascii_case(decision.contents_sha256.trim()) {
            return Err(Error::conflict(format!(
                "the contents digest named is not the one recorded for version {} of plugin \
                 `{id}` ({contents})",
                decision.version
            )));
        }
        let accepted: BTreeSet<&str> = decision.accept_removed.iter().map(String::as_str).collect();
        if accepted != removed.iter().map(String::as_str).collect::<BTreeSet<_>>()
            || decision.accept_removed.len() != removed.len()
        {
            return Err(Error::conflict(format!(
                "recovering version {} of plugin `{id}` removes exactly these restrictions; \
                 list them: {}",
                decision.version,
                if removed.is_empty() {
                    "none".to_owned()
                } else {
                    removed.join(", ")
                }
            )));
        }
        let overrides = self.signer_problem_of(&state, id, &verification);
        let exemption = Exemption {
            id: id.clone(),
            key: verification.key().map(str::to_ascii_lowercase),
            reason: decision.reason.clone(),
        };
        if record.version == decision.version {
            // The active version itself: start it again with the exemption.
            let package = self.load_package(&record)?;
            let mut next_record = record.clone();
            next_record.status = PluginStatus::Enabled;
            next_record.hold = None;
            next_record.review_reasons.clear();
            let prepared = self.ready(&next_record, package).await?;
            next_record.restrictions = prepared.restrictions.clone();
            next_record.security_critical = prepared.security_critical;
            next_record.artifact = prepared.artifact.clone().or(next_record.artifact);
            let mut next = state.clone();
            next.plugins.insert(id.clone(), next_record);
            next.exemptions
                .entry(contents.to_ascii_lowercase())
                .or_insert_with(|| exemption.clone());
            let committed = self.commit(id, prepared)?;
            if let Err(error) = self.persist(&state, &next).await {
                self.revert(committed);
                return Err(error);
            }
            self.release_stubs(id);
            self.running_again(id);
            *state = next;
        } else {
            self.activate_locked(
                &mut state,
                id,
                &decision.version,
                Activation::Recovery(exemption),
            )
            .await?;
        }
        tracing::warn!(plugin = %id, version = %decision.version, contents = %contents, reason = %decision.reason, "version recovered despite its signer by an administrator's decision");
        Ok(RecoveryRecord {
            id: id.clone(),
            version: decision.version.clone(),
            contents_sha256: contents,
            signer: verification.key().map(str::to_owned),
            overrides,
            replaced: record.version.clone(),
            removed_restrictions: removed,
            reason: decision.reason.clone(),
        })
    }

    /// Activate every staged candidate whose only reason to wait was the site's minimum
    /// release age and that is old enough now under `policy`. The state row's
    /// [`StagedCandidate::soak_until`] only says which candidates to look at: each is
    /// re-decided in full as an upgrade, its wait recomputed from the ledger's soak clock
    /// (anything an administrator must see stages it again; a release still too young is
    /// staged again with its true `soak_until`). The kernel calls this periodically.
    /// Returns what was activated.
    pub async fn promote_soaked(&self, policy: &InstallPolicy) -> Result<Vec<InstalledPlugin>> {
        let Some(release_age) = &policy.release_age else {
            return Ok(Vec::new());
        };
        if self.adoption_pending {
            // Nothing the ledger records is trusted yet, its soak clocks included.
            return Ok(Vec::new());
        }
        let now = release_age.now();
        let due: Vec<(Identifier, StagedCandidate)> = {
            let state = self.state.lock().await;
            state
                .plugins
                .values()
                .filter_map(|record| {
                    record
                        .staged
                        .clone()
                        .filter(|staged| staged.soak_until.is_some_and(|until| until <= now))
                        .map(|staged| (record.id.clone(), staged))
                })
                .collect()
        };
        let mut promoted = Vec::new();
        for (id, staged) in due {
            let package = self.load_from(
                &self.staged_dir(&id, &staged),
                &id,
                &staged.version,
                &staged.manifest_sha256,
                &staged.component_sha256,
                Some(&staged.contents_sha256),
            );
            let installed = match package {
                Ok(package) => self
                    .install_package(package, policy)
                    .await
                    .and_then(|outcome| outcome.map_err(|refusal| refusal.error)),
                Err(error) => Err(error),
            };
            let installed = match installed {
                Ok(installed) => installed,
                Err(error) => {
                    tracing::warn!(plugin = %id, version = %staged.version, %error, "a soaked candidate could not be activated; it stays staged");
                    continue;
                }
            };
            if !installed.staged {
                tracing::info!(plugin = %id, version = %installed.version, "release aged past the site's minimum release age; activated");
                promoted.push(installed);
            }
        }
        Ok(promoted)
    }

    /// Every plugin that is enabled or held and subscribed to hooks scoped to subtype
    /// `subtype` of entity type `entity_type` (`entity.<type>.<subtype>.…`), with those hooks
    /// and the restrictions among them, ordered by id. Plugin hooks bind to the literal
    /// subtype name, so renaming (or deleting) the subtype silently unbinds every one of
    /// them, and with them the restrictions listed: the kernel refuses such a change while
    /// this is non-empty, or lists it for an itemised confirmation. For a held plugin the
    /// restrictions are its denying stubs' (its active and recent versions'). See
    /// [`subtype_bindings`](Self::subtype_bindings) for disabled plugins and candidates, and
    /// [`type_restrictors`](Self::type_restrictors) for type-level restriction hooks.
    pub async fn subtype_subscribers(
        &self,
        entity_type: &str,
        subtype: &str,
    ) -> Result<Vec<SubtypeSubscriber>> {
        Ok(self
            .subtype_bindings(entity_type, subtype)
            .await?
            .into_iter()
            .filter(|binding| matches!(binding.state, BindingState::Enabled | BindingState::Held))
            .map(|binding| SubtypeSubscriber {
                id: binding.id,
                version: binding.version,
                held: binding.state == BindingState::Held,
                hooks: binding.hooks,
                restrictions: binding.restrictions,
            })
            .collect())
    }

    /// Every plugin bound by name to subtype `subtype` of entity type `entity_type`
    /// (`entity.<type>.<subtype>.…` hooks), in any state, ordered by id: enabled, held,
    /// installed but disabled (or awaiting review), and staged candidates that would
    /// subscribe (listed separately from the plugin's active version, with the candidate's
    /// version), each flagged ([`BindingState`]). The kernel refuses renaming or deleting
    /// the subtype for the enabled and held ones ([`subtype_subscribers`](Self::subtype_subscribers))
    /// and warns about the others: enabling or approving them after the change would bind
    /// to nothing.
    pub async fn subtype_bindings(
        &self,
        entity_type: &str,
        subtype: &str,
    ) -> Result<Vec<SubtypeBinding>> {
        let scoped = |hook: &str| {
            let segments: Vec<&str> = hook.split('.').collect();
            segments.len() >= 4
                && segments[0] == "entity"
                && segments[1] == entity_type
                && segments[2] == subtype
        };
        let state = self.state.lock().await;
        let mut found = Vec::new();
        for record in state.plugins.values() {
            let held = self.held_reason(record).is_some();
            let meant = record.status == PluginStatus::Enabled || held;
            let manifest = self.read_manifest(record).ok();
            let restrictions = if held {
                self.stub_material(record)
            } else if meant {
                self.restrictions_of(record)
            } else {
                manifest
                    .as_ref()
                    .map(|manifest| self.restrictions_with(manifest, &manifest.requested()).0)
                    .unwrap_or_default()
            };
            let state = match (held, meant) {
                (true, _) => BindingState::Held,
                (false, true) => BindingState::Enabled,
                (false, false) => BindingState::Disabled,
            };
            found.extend(bound(
                record,
                &record.version,
                state,
                manifest.as_ref(),
                &restrictions,
                &scoped,
            ));
            if let Some(staged) = &record.staged
                && let Ok(manifest) = self.read_manifest_at(&self.staged_dir(&record.id, staged))
            {
                let restrictions = self.restrictions_with(&manifest, &manifest.requested()).0;
                found.extend(bound(
                    record,
                    &staged.version,
                    BindingState::Staged,
                    Some(&manifest),
                    &restrictions,
                    &scoped,
                ));
            }
        }
        Ok(found)
    }

    /// Every plugin, enabled or held, with a restriction hook at type level for
    /// `entity_type` (`entity.<type>.<event>`, such as `entity.content.access`), with its
    /// type-level hooks of that type and the restrictions among them, ordered by id. Such a
    /// hook receives every subtype of the type and may branch on the subtype name in its
    /// payload, so renaming a subtype can lift what it restricts as surely as unbinding a
    /// subtype-scoped hook: the kernel refuses a subtype rename (or deletion) while this is
    /// non-empty, as it does for [`subtype_subscribers`](Self::subtype_subscribers). For a
    /// held plugin the restrictions are its denying stubs'.
    pub async fn type_restrictors(&self, entity_type: &str) -> Result<Vec<SubtypeSubscriber>> {
        let type_level = |hook: &str| {
            let segments: Vec<&str> = hook.split('.').collect();
            segments.len() == 3 && segments[0] == "entity" && segments[1] == entity_type
        };
        let state = self.state.lock().await;
        let mut found = Vec::new();
        for record in state.plugins.values() {
            let held = self.held_reason(record).is_some();
            if record.status != PluginStatus::Enabled && !held {
                continue;
            }
            let restrictions = if held {
                self.stub_material(record)
            } else {
                self.restrictions_of(record)
            };
            let state = if held {
                BindingState::Held
            } else {
                BindingState::Enabled
            };
            let manifest = self.read_manifest(record).ok();
            if let Some(binding) = bound(
                record,
                &record.version,
                state,
                manifest.as_ref(),
                &restrictions,
                &type_level,
            )
            .filter(|binding| !binding.restrictions.is_empty())
            {
                found.push(SubtypeSubscriber {
                    id: binding.id,
                    version: binding.version,
                    held,
                    hooks: binding.hooks,
                    restrictions: binding.restrictions,
                });
            }
        }
        Ok(found)
    }

    /// Every installed plugin, ordered by id. A plugin whose files cannot be read is
    /// listed with [`InstalledPlugin::error`] set instead of failing the whole list.
    ///
    /// A read: it writes nothing, not even a failed probation's rollback (eighth review Y11),
    /// so it may run anywhere, under the kernel's authority gate included (where a write
    /// outside the gate's transaction would wait on SQLite's single writer). The rollback
    /// itself is in force the moment the probation fails; recording it is a gated step
    /// ([`enforce_probation`](Self::enforce_probation): plugin maintenance, or any lifecycle
    /// change).
    pub async fn list(&self) -> Result<Vec<InstalledPlugin>> {
        let state = self.state.lock().await;
        Ok(state
            .plugins
            .values()
            .map(|record| match self.read_manifest(record) {
                Ok(manifest) => self.describe(record, manifest),
                Err(error) => self.describe_unreadable(record, &error),
            })
            .collect())
    }

    /// The ids of all plugins that were ever installed here: their publishers stay pinned after
    /// they are uninstalled.
    pub async fn ever_installed(&self) -> BTreeSet<Identifier> {
        self.state.lock().await.publishers.keys().cloned().collect()
    }

    /// Every installed version of a plugin, lowest first (a staged candidate is not one).
    pub async fn versions(&self, id: &Identifier) -> Result<Vec<InstalledVersion>> {
        let state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        let mut versions: Vec<InstalledVersion> = record
            .retained
            .iter()
            .map(|retained| InstalledVersion {
                version: retained.version.clone(),
                current: false,
                previous: record.previous.as_ref() == Some(&retained.version),
                granted: retained.granted.clone(),
                verification: retained.verification.clone(),
                contents_sha256: retained.contents_sha256.clone(),
                restrictions: restriction::names(&retained.restrictions),
            })
            .collect();
        versions.push(InstalledVersion {
            version: record.version.clone(),
            current: true,
            previous: false,
            granted: record.granted.clone(),
            verification: record.verification.clone(),
            contents_sha256: record.contents_sha256.clone(),
            restrictions: restriction::names(&self.restrictions_of(record)),
        });
        versions.sort_by(|a, b| a.version.cmp(&b.version));
        Ok(versions)
    }

    /// Enabled plugins that depend on `id` (what blocks disabling or uninstalling it).
    pub async fn enabled_dependents(&self, id: &Identifier) -> Result<Vec<Identifier>> {
        let state = self.state.lock().await;
        if !state.plugins.contains_key(id) {
            return Err(Error::not_found(format!("plugin `{id}`")));
        }
        Ok(deps::enabled_dependents(&self.graph(&state), id))
    }

    /// Return to the version that was active before the current one (see
    /// [`activate`](Self::activate)). Rolling back twice returns to where you started.
    pub async fn rollback(&self, id: &Identifier) -> Result<InstalledPlugin> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        let previous = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?
            .previous
            .clone()
            .ok_or_else(|| {
                Error::conflict(format!(
                    "plugin `{id}` has no previous version to roll back to"
                ))
            })?;
        self.activate_locked(&mut state, id, &previous, Activation::Requested)
            .await
    }

    /// Make an installed (retained) `version` the active one. Its files are checked against
    /// the digests recorded at install. If it needs review — it had capabilities that are
    /// not granted now, declares hooks, routes or permissions the current version does
    /// not, or is signed by another key than the pinned one — it is staged for review
    /// beside the running version instead (approve it with [`approve`](Self::approve)).
    /// Otherwise it is started, then swapped in; if it cannot be started the current
    /// version keeps running and the error is returned. The replaced version is retained
    /// and becomes the previous one.
    pub async fn activate(
        &self,
        id: &Identifier,
        version: &semver::Version,
    ) -> Result<InstalledPlugin> {
        self.enforce_probation().await;
        let mut state = self.state.lock().await;
        self.activate_locked(&mut state, id, version, Activation::Requested)
            .await
    }

    async fn activate_locked(
        &self,
        state: &mut PluginState,
        id: &Identifier,
        version: &semver::Version,
        mode: Activation,
    ) -> Result<InstalledPlugin> {
        let requested = matches!(mode, Activation::Requested);
        let record = state
            .plugins
            .get(id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        if &record.version == version {
            let manifest = self.read_manifest(&record)?;
            return Ok(self.describe(&record, manifest));
        }
        let index = record
            .retained
            .iter()
            .position(|retained| &retained.version == version)
            .ok_or_else(|| {
                Error::not_found(format!(
                    "version {version} of plugin `{id}` (installed: {})",
                    record
                        .installed_versions()
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
        let target = record.retained[index].clone();
        let package = self.load_version(
            id,
            &target.version,
            &target.manifest_sha256,
            &target.component_sha256,
            target.contents_sha256.as_deref(),
        )?;
        // A version signed by a revoked or no longer trusted key never runs again (unless
        // an administrator recovers exactly these contents).
        if !matches!(mode, Activation::Recovery(_)) {
            self.check_signer(
                state,
                id,
                &target.verification,
                target.contents_sha256.as_deref(),
            )?;
        }
        let (_, artifact) = self.compile_checked(&package, target.artifact.as_ref())?;

        let pinned: Option<String> = state
            .publishers
            .get(id)
            .and_then(|ledger| ledger.pinned().map(|key| key.map(str::to_owned)))
            .unwrap_or_else(|| record.publisher().map(str::to_owned));
        let publisher_change = self.doubted_change(
            id,
            pinned.as_deref(),
            target.verification.key(),
            publisher_change(id, pinned.as_deref(), target.verification.key(), None),
        );
        let mut reasons: Vec<String> = target
            .granted
            .difference(&record.granted)
            .map(|capability| format!("capability `{capability}` is not granted now"))
            .collect();
        let weakening = self.weakening(
            &record,
            &package.manifest,
            &target
                .granted
                .intersection(&record.granted)
                .cloned()
                .collect(),
        );
        reasons.extend(weakening.reasons());
        match self.read_manifest(&record) {
            Ok(current) => reasons.extend(
                widened_surface(&current, &package.manifest)
                    .into_iter()
                    .map(|change| format!("declares {change}")),
            ),
            Err(error) => reasons.push(format!("current manifest unreadable: {error}")),
        }
        let granted: BTreeSet<Capability> = target
            .granted
            .intersection(&record.granted)
            .cloned()
            .collect();
        reasons.extend(
            package
                .manifest
                .requested()
                .difference(&granted)
                .map(|capability| format!("capability `{capability}` was never granted")),
        );
        if let Some(change) = &publisher_change {
            reasons.push(self.change_reason(id, change));
        }
        // Restoring the version a failed probation replaced, or an administrator's itemised
        // recovery, returns to what ran before with what it had.
        let granted = if requested {
            granted
        } else {
            target.granted.clone()
        };
        if requested && !reasons.is_empty() {
            let contents_sha256 = target.contents_sha256.clone().unwrap_or_else(|| {
                format!("{}:{}", target.manifest_sha256, target.component_sha256)
            });
            let candidate = StagedCandidate {
                version: target.version.clone(),
                verification: target.verification.clone(),
                manifest_sha256: target.manifest_sha256.clone(),
                component_sha256: target.component_sha256.clone(),
                contents_sha256,
                artifact: artifact.or(target.artifact.clone()),
                publisher_change,
                reasons,
                retained: true,
                staged_at: unix_now(),
                removes: weakening.removed,
                drops_security_critical: weakening.drops_security_critical,
                soak_until: None,
            };
            return self.stage(state, &record, candidate, None).await;
        }
        let status = match (record.status, target.status) {
            _ if !requested => PluginStatus::Enabled,
            (PluginStatus::Enabled, _) => PluginStatus::Enabled,
            (PluginStatus::NeedsReview, PluginStatus::Enabled) => PluginStatus::Enabled,
            _ => PluginStatus::Disabled,
        };
        let suspensions = self.replacement(
            state,
            id,
            deps::Node {
                version: target.version.clone(),
                enabled: status == PluginStatus::Enabled,
                dependencies: package.manifest.dependencies.clone(),
            },
            "activate this version of",
        )?;

        let (target_restrictions, target_critical) =
            self.restrictions_with(&package.manifest, &granted);
        let mut retained = record.retained.clone();
        retained.remove(index);
        retained.push(record.to_retained());
        retained.sort_by(|a, b| a.version.cmp(&b.version));
        let mut next_record = PluginRecord {
            id: id.clone(),
            version: target.version.clone(),
            status,
            granted,
            verification: target.verification.clone(),
            manifest_sha256: target.manifest_sha256.clone(),
            component_sha256: target.component_sha256.clone(),
            artifact: artifact.or(target.artifact.clone()),
            previous: Some(record.version.clone()),
            retained,
            contents_sha256: target.contents_sha256.clone(),
            publisher_change: None,
            staged: record.staged.clone().filter(|staged| !staged.retained),
            review_reasons: Vec::new(),
            restrictions: target_restrictions,
            security_critical: target_critical,
            hold: None,
            // Kept while it stays out of force; it runs again only through an enable or an
            // approval that lists it (seventh review X15).
            last_enforced: if status == PluginStatus::Enabled {
                Vec::new()
            } else {
                record.last_enforced.clone()
            },
            structure_notes: if status == PluginStatus::Enabled {
                Vec::new()
            } else {
                record.structure_notes.clone()
            },
            kind: Self::kind_of(&record, &package)?,
        };
        let manifest = package.manifest.clone();
        let committed = if status == PluginStatus::Enabled {
            let prepared = self.ready(&next_record, package).await?;
            next_record.artifact = prepared.artifact.clone().or(next_record.artifact);
            next_record.restrictions = prepared.restrictions.clone();
            next_record.security_critical = prepared.security_critical;
            if requested && record.status == PluginStatus::Enabled {
                self.start_probation(id, &prepared, &record);
            }
            Some(self.commit(id, prepared)?)
        } else {
            None
        };
        let mut next = state.clone();
        next.plugins.insert(id.clone(), next_record.clone());
        suspend(&mut next, &suspensions);
        if let Activation::Recovery(exemption) = &mode
            && let Some(contents) = &next_record.contents_sha256
        {
            next.exemptions
                .entry(contents.to_ascii_lowercase())
                .or_insert_with(|| exemption.clone());
        }
        if let Err(error) = self.persist(state, &next).await {
            if let Some(committed) = committed {
                self.revert(committed);
            }
            return Err(error);
        }
        if committed.is_none() {
            // The replaced version stops only now that the change is saved (it is not
            // meant to be enabled: no stubs).
            self.stop(id);
            self.release_stubs(id);
        } else {
            self.release_stubs(id);
            self.running_again(id);
        }
        self.hold_suspended(&next, &suspensions);
        *state = next;
        tracing::info!(plugin = %id, version = %version, from = %record.version, "plugin version activated");
        Ok(self.describe(&next_record, manifest))
    }

    /// Call a hook the plugin declared, directly (not through the bus).
    pub async fn call_hook(&self, id: &Identifier, hook: &str, payload: Value) -> Result<Value> {
        let plugin = self.active_plugin(id)?;
        if !plugin.manifest.hooks.iter().any(|h| h.name == hook) {
            return Err(Error::not_found(format!(
                "hook `{hook}` is not declared by plugin `{id}`"
            )));
        }
        plugin.invoker.hook(hook, payload, true).await
    }

    /// Route a request to one of the plugin's declared routes **of the administration
    /// area**, enforcing the route's permission, filtering headers and validating any UI
    /// document returned (see [`crate::response`]). A public route or webhook is not found
    /// here: each has its own way in.
    pub async fn handle_request(
        &self,
        id: &Identifier,
        request: PluginRequest,
    ) -> Result<PluginResponse> {
        let scope = scope_of(&request, None);
        self.handle(id, request, scope, |route| route.audience.is_admin())
            .await
    }

    /// [`handle_request`](Self::handle_request) or
    /// [`handle_public_request`](Self::handle_public_request), telling the plugin's host
    /// services which request it is: `handle` is the host's own name for it
    /// ([`RequestScope::handle`]), never shown to the plugin.
    pub async fn handle_request_as(
        &self,
        id: &Identifier,
        request: PluginRequest,
        audience: crate::Audience,
        handle: String,
    ) -> Result<PluginResponse> {
        let scope = scope_of(&request, Some(handle));
        self.handle(id, request, scope, |route| {
            route.audience == audience && !route.webhook
        })
        .await
    }

    /// [`handle_request`](Self::handle_request) for the plugin's public routes, which
    /// anonymous visitors may call. The caller has checked the CSRF token of a request that
    /// changes something and the client's rate limit.
    pub async fn handle_public_request(
        &self,
        id: &Identifier,
        request: PluginRequest,
    ) -> Result<PluginResponse> {
        let scope = scope_of(&request, None);
        self.handle(id, request, scope, |route| {
            !route.audience.is_admin() && !route.webhook
        })
        .await
    }

    /// Hand another service's call to the plugin's webhook route. It gets the raw body, the
    /// content type and the signature headers its manifest names, no principal whatever
    /// session the request carried, and answers a status and a short text. The caller has
    /// checked the client's rate limit; there is no CSRF token to check.
    pub async fn handle_webhook(
        &self,
        id: &Identifier,
        request: PluginRequest,
    ) -> Result<WebhookReply> {
        let request = PluginRequest {
            principal: PluginPrincipal::default(),
            ..request
        };
        let (response, _) = self
            .answer(id, request, None, |route| route.webhook)
            .await?;
        harden_webhook(response)
    }

    async fn handle(
        &self,
        id: &Identifier,
        request: PluginRequest,
        scope: RequestScope,
        serves: impl Fn(&Route) -> bool,
    ) -> Result<PluginResponse> {
        let is_post = request.method == Method::Post.as_str();
        let (response, plugin) = self.answer(id, request, Some(scope), serves).await?;
        let redirects = is_post.then_some(&*plugin.invoker.context.granted);
        let response = harden_response(response, &plugin.manifest.mount(), redirects)?;
        if let Some(document) = &response.ui {
            plugin.manifest.check_slots(document)?;
        }
        Ok(response)
    }

    /// Run job `name` of the plugin: one it queued (whatever its name), or a schedule its
    /// manifest declares. An error means "try again later", except
    /// [`Error::NotFound`]/[`Error::AccessDenied`]: the plugin does not run or may have no
    /// jobs (any more).
    pub async fn run_job(&self, id: &Identifier, name: &str, payload: &Value) -> Result<()> {
        let plugin = self.active_plugin(id)?;
        if !plugin.invoker.context.granted.contains(&Capability::Jobs) {
            return Err(Error::access_denied("requires the `jobs` capability"));
        }
        crate::services::check_job(name, payload, &crate::services::JobOptions::default())
            .map_err(Error::from)?;
        plugin.invoker.job(name, payload).await
    }

    /// Deliver a notification that was kept ([`Host::keep_notification`]), as the plugin's grant
    /// allows now, and wait for it. An error that says the plugin has no place
    /// ([`Failure::Busy`](crate::hook_policy::Failure::Busy), `Suspended`) came before it ran.
    pub async fn deliver_kept(&self, id: &Identifier, hook: &str, payload: Value) -> Result<()> {
        let plugin = self.active_plugin(id)?;
        if !plugin.manifest.hooks.iter().any(|h| h.name == hook) {
            return Err(Error::access_denied(format!(
                "plugin `{id}` does not subscribe to `{hook}` any more"
            )));
        }
        plugin.invoker.kept(hook, &payload).await
    }

    /// Whether [`handle_request`](Self::handle_request) would pass `request` on, by all but its
    /// body: asked before that is read.
    pub fn admits(&self, id: &Identifier, request: &PluginRequest) -> Result<()> {
        let plugin = self.active_plugin(id)?;
        let path = request.path.trim_start_matches('/');
        let serves = |route: &Route| route.audience.is_admin();
        admitted(&plugin.manifest, request, path, serves).map(drop)
    }

    /// [`admits`](Self::admits) for [`handle_public_request`](Self::handle_public_request).
    pub fn admits_public(&self, id: &Identifier, request: &PluginRequest) -> Result<()> {
        let plugin = self.active_plugin(id)?;
        let path = request.path.trim_start_matches('/');
        let serves = |route: &Route| !route.audience.is_admin() && !route.webhook;
        admitted(&plugin.manifest, request, path, serves).map(drop)
    }

    /// Find the route among those `serves` accepts, check its permission and ask the plugin.
    async fn answer(
        &self,
        id: &Identifier,
        request: PluginRequest,
        scope: Option<RequestScope>,
        serves: impl Fn(&Route) -> bool,
    ) -> Result<(wit::Response, Arc<ActivePlugin>)> {
        let plugin = self.active_plugin(id)?;
        let path = request.path.trim_start_matches('/');
        let route = admitted(&plugin.manifest, &request, path, serves)?;
        let principal = serde_json::to_string(&request.principal).map_err(Error::internal)?;
        let headers = request
            .headers
            .into_iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), value))
            .filter(|(name, _)| {
                if name == DRAWN_HEADER {
                    false
                } else if route.webhook {
                    name == "content-type" || route.signature_headers.contains(name)
                } else {
                    FORWARDED_REQUEST_HEADERS.contains(&name.as_str())
                }
            })
            .chain(request.drawn.map(|drawn| (DRAWN_HEADER.to_owned(), drawn)))
            .collect();
        let class = if request.principal.user_id.is_some() {
            PrincipalClass::Authenticated
        } else {
            PrincipalClass::Anonymous
        };
        let response = plugin
            .invoker
            .request(
                wit::Request {
                    method: request.method,
                    path: path.to_owned(),
                    route: route.path.clone(),
                    params: route.params(path),
                    query: request.query,
                    headers,
                    body: request.body,
                    principal,
                    mount: request.mount.unwrap_or_else(|| plugin.manifest.mount()),
                    language: if request.language.is_empty() {
                        "en".to_owned()
                    } else {
                        request.language
                    },
                },
                class,
                scope.map(|scope| {
                    Arc::new(RequestScope {
                        admin: route.audience.is_admin(),
                        ..scope
                    })
                }),
            )
            .await?;
        Ok((response, plugin))
    }

    /// The page of each running plugin that the administration's menu leads to
    /// ([`Manifest::main_page`]), by id. Cheap: no I/O, and no plugin is asked.
    pub fn main_pages(&self) -> Vec<MainPage> {
        let slots = self.slots.read().unwrap_or_else(PoisonError::into_inner);
        let page = |(id, slot): (&Identifier, &Arc<Slot>)| {
            let plugin = slot.current()?;
            let manifest = &plugin.manifest;
            let route = manifest.main_page()?;
            Some(MainPage {
                plugin: id.clone(),
                label: match &route.title {
                    Some(title) if manifest.main_page.is_some() => title.clone(),
                    _ => manifest.name.clone(),
                },
                href: format!("{}{}", manifest.mount(), route.path),
                permission: route.permission.clone(),
            })
        };
        let mut pages: Vec<MainPage> = slots.iter().filter_map(page).collect();
        pages.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        pages
    }

    /// What the running package `id` offers others (`None`: it does not run), for a
    /// [`PackagesService`](crate::PackagesService).
    pub fn callee(&self, id: &Identifier) -> Option<Callee> {
        let plugin = self.active_plugin(id).ok()?;
        Some(Callee {
            version: plugin.manifest.version.clone(),
            actions: plugin.manifest.actions.clone(),
        })
    }

    /// The running packages that answer `filter` of `owner`, by their priority and then their
    /// id, for a [`PackagesService`](crate::PackagesService).
    pub fn filter_handlers(&self, owner: &Identifier, filter: &str) -> Vec<FilterHandler> {
        let slots = self.slots.read().unwrap_or_else(PoisonError::into_inner);
        let mut found: Vec<(i32, Identifier)> = slots
            .iter()
            .filter_map(|(id, slot)| {
                let plugin = slot.current()?;
                let mut handlers = plugin.manifest.filter_handlers.iter();
                let handler =
                    handlers.find(|entry| &entry.package == owner && entry.filter == filter)?;
                Some((handler.priority, id.clone()))
            })
            .collect();
        found.sort();
        found
            .into_iter()
            .map(|(_, id)| FilterHandler {
                package: id.to_string(),
            })
            .collect()
    }

    /// Have the callee do what `call` asks, with its own capabilities, for a
    /// [`PackagesService`](crate::PackagesService). What the broker checked is not checked
    /// again, but that the callee declares it.
    pub async fn run_action(&self, call: NestedCall) -> Result<Value> {
        let plugin = self.active_plugin(&call.callee)?;
        let manifest = &plugin.manifest;
        let declared = match &call.call.from {
            CallFrom::Filter { id } => manifest
                .filter_handlers
                .iter()
                .any(|entry| entry.package.as_str() == id && entry.filter == call.name),
            CallFrom::Package { .. } | CallFrom::Host { .. } => manifest
                .actions
                .iter()
                .any(|action| action.name == call.name),
        };
        if !declared {
            return Err(Error::not_found("action"));
        }
        plugin.invoker.action(call).await
    }

    /// What the plugin answers for one of its `[[pieces]]`, for the visitor of `scope`; the
    /// caller checks the document as it does a page's, and [`Manifest::check_slots`]. A piece
    /// that is cached with the page is drawn for nobody in particular; one that is not may ask
    /// about the visitor, and is told who they are (`visitor`: `account` and `roles`) only
    /// with `visitor:read`. Looking at a page changes nothing: `scope.changes` is not passed on.
    pub async fn draw_piece(
        &self,
        id: &Identifier,
        name: &str,
        mut input: serde_json::Map<String, Value>,
        scope: RequestScope,
        roles: &BTreeSet<String>,
    ) -> Result<Value> {
        let plugin = self.active_plugin(id)?;
        let granted = &plugin.invoker.context.granted;
        let mut pieces = plugin.manifest.pieces.iter();
        let piece = pieces
            .find(|piece| piece.name == name)
            .ok_or_else(|| Error::not_found("piece"))?;
        if !granted.contains(&Capability::PagePieces) {
            return Err(Error::access_denied(
                "requires the `page:pieces` capability",
            ));
        }
        let personal = piece.cache == PieceCache::None;
        input.insert("name".to_owned(), Value::from(name));
        input.remove("visitor");
        if personal && granted.contains(&Capability::VisitorRead) {
            let visitor = serde_json::json!({ "account": scope.account, "roles": roles });
            input.insert("visitor".to_owned(), visitor);
        }
        let scope = personal.then(|| {
            Arc::new(RequestScope {
                admin: false,
                changes: false,
                ..scope
            })
        });
        let hook = format!("{id}.piece");
        plugin
            .invoker
            .piece(&hook, &Value::Object(input), scope)
            .await
    }

    /// One asset of the active version of an enabled plugin (see [`crate::assets`]):
    /// `version` must be the active version and `path` (relative to `assets/`) a file the
    /// package carries with an allowed type and size. Anything else is not found.
    pub async fn asset(
        &self,
        id: &Identifier,
        version: &semver::Version,
        path: &str,
    ) -> Result<PluginAsset> {
        let not_found = || Error::not_found("asset");
        let plugin = self.active_plugin(id).map_err(|_| not_found())?;
        if &plugin.manifest.version != version {
            return Err(not_found());
        }
        // The request path is only ever a lookup key; the file read is the index's own.
        let (known, digest) = plugin.assets.get_key_value(path).ok_or_else(not_found)?;
        let content_type = assets::content_type(known).ok_or_else(not_found)?;
        let file = self.version_dir(id, version).join(ASSETS_DIR).join(known);
        let mut body = Vec::new();
        tokio::fs::File::open(&file)
            .await
            .map_err(|_| not_found())?
            .take(assets::MAX_ASSET_BYTES + 1)
            .read_to_end(&mut body)
            .await
            .map_err(Error::storage)?;
        if body.len() as u64 > assets::MAX_ASSET_BYTES {
            tracing::warn!(plugin = %id, asset = known, "asset too large to serve");
            return Err(not_found());
        }
        if Sha256::digest(&body).as_slice() != digest.as_slice() {
            return Err(Error::plugin(format!(
                "asset `{known}` of plugin `{id}` {version} was modified after installation"
            )));
        }
        let etag = format!("\"{version}-{}\"", hex::encode(&digest[..8]));
        Ok(PluginAsset::new(content_type, body, etag))
    }

    /// The identity of the running version of package `id` — `id@version#contents digest` —
    /// or `None` while it is not running. Cheap (no I/O): callers that keep something built
    /// from a package's files compare it to know when to rebuild.
    pub fn running_identity(&self, id: &Identifier) -> Option<String> {
        self.active_plugin(id)
            .ok()
            .map(|plugin| plugin.invoker.scope.clone())
    }

    /// The manifest of the running version of package `id`, or `None` while it is not
    /// running. Cheap (no I/O).
    pub fn running_manifest(&self, id: &Identifier) -> Option<Manifest> {
        self.active_plugin(id)
            .ok()
            .map(|plugin| plugin.manifest.clone())
    }

    /// The manifest and every asset of the running version of **theme** package `id`, read
    /// from its installed files and checked against the digests recorded at install (a file
    /// changed since is an error, never served). Not found unless `id` is a running theme
    /// whose record pins its package digest.
    pub async fn theme_files(&self, id: &Identifier) -> Result<ThemeFiles> {
        let not_found = || Error::not_found(format!("running theme `{id}`"));
        let plugin = self.active_plugin(id).map_err(|_| not_found())?;
        if !plugin.manifest.is_theme() {
            return Err(not_found());
        }
        let version = plugin.manifest.version.clone();
        let dir = self.version_dir(id, &version).join(ASSETS_DIR);
        let limit = ArchiveLimits::default().max_file_bytes;
        let mut files = BTreeMap::new();
        for (path, digest) in &plugin.assets {
            let mut body = Vec::new();
            tokio::fs::File::open(dir.join(path))
                .await
                .map_err(Error::storage)?
                .take(limit + 1)
                .read_to_end(&mut body)
                .await
                .map_err(Error::storage)?;
            if Sha256::digest(&body).as_slice() != digest.as_slice() {
                return Err(Error::plugin(format!(
                    "file `{path}` of theme `{id}` {version} was modified after installation"
                )));
            }
            files.insert(path.clone(), body);
        }
        Ok(ThemeFiles {
            manifest: plugin.manifest.clone(),
            identity: plugin.invoker.scope.clone(),
            files,
        })
    }

    /// The interface catalogues of the running version of package `id` (`(language, source)`,
    /// its manifest's `[catalogues]`), read from its installed files, checked against the
    /// digests recorded at install and checked again as catalogues (`corlith_i18n`). Empty
    /// while it is not running.
    pub async fn running_catalogues(&self, id: &Identifier) -> Result<Vec<(String, String)>> {
        let Ok(plugin) = self.active_plugin(id) else {
            return Ok(Vec::new());
        };
        let version = plugin.manifest.version.clone();
        let dir = self.version_dir(id, &version).join(ASSETS_DIR);
        let limit = ArchiveLimits::default().max_file_bytes;
        let mut catalogues = Vec::new();
        for (language, path) in &plugin.manifest.catalogues {
            let Some(digest) = plugin.assets.get(path) else {
                return Err(Error::plugin(format!(
                    "catalogue `{path}` of `{id}` {version} is not among its recorded files"
                )));
            };
            let mut body = Vec::new();
            tokio::fs::File::open(dir.join(path))
                .await
                .map_err(Error::storage)?
                .take(limit + 1)
                .read_to_end(&mut body)
                .await
                .map_err(Error::storage)?;
            if Sha256::digest(&body).as_slice() != digest.as_slice() {
                return Err(Error::plugin(format!(
                    "file `{path}` of `{id}` {version} was modified after installation"
                )));
            }
            let source = String::from_utf8(body)
                .map_err(|_| Error::plugin(format!("catalogue `{path}` of `{id}` is not UTF-8")))?;
            corlith_i18n::check_package(id.as_str(), &source).map_err(|problems| {
                Error::plugin(format!(
                    "catalogue `{path}` of `{id}` was refused: {problems:?}"
                ))
            })?;
            catalogues.push((language.clone(), source));
        }
        Ok(catalogues)
    }

    /// The effective value of every declared setting of plugin `id` (see
    /// [`crate::config`]).
    pub async fn config(&self, id: &Identifier) -> Result<BTreeMap<Identifier, Option<Value>>> {
        let manifest = {
            let state = self.state.lock().await;
            let record = state
                .plugins
                .get(id)
                .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
            self.read_manifest(record)?
        };
        config::effective_config(&*self.services.host, &manifest).await
    }

    /// The SBOM of the installed (active) version of plugin `id`, checked against the
    /// package digest recorded at install (`None` when it carries none, or when the
    /// record predates package digests).
    pub async fn sbom(&self, id: &Identifier) -> Result<Option<Sbom>> {
        let state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        if record.contents_sha256.is_none() {
            return Ok(None);
        }
        Ok(self.load_package(record)?.sbom().cloned())
    }

    /// What an administrator must see before enabling plugin `id`: capabilities with
    /// their descriptions, every hook with what it reveals and allows (or why it is
    /// refused), routes, permissions, the publisher and the consent digest.
    pub async fn review(&self, id: &Identifier) -> Result<PluginReview> {
        let state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        let manifest = self.read_manifest(record)?;
        let mut review = self.review_of(&manifest);
        review.version = record.version.clone();
        review.manifest_sha256 = record.manifest_sha256.clone();
        review.consent_sha256 = record.consent_sha256();
        review.verification = record.verification.clone();
        review.publisher_change = record.publisher_change.clone();
        review.reasons = record.review_reasons.clone();
        let own = self.restrictions_of(record);
        review.removed_restrictions =
            restriction::names(&restriction::removed(&self.stub_material(record), &own));
        review
            .removed_restrictions
            .extend(record.structure_notes.iter().cloned());
        Ok(review)
    }

    /// [`review`](Self::review) of the candidate staged beside plugin `id`: what
    /// [`approve`](Self::approve) would run.
    pub async fn review_candidate(&self, id: &Identifier) -> Result<PluginReview> {
        let state = self.state.lock().await;
        let staged = state
            .plugins
            .get(id)
            .and_then(|record| record.staged.clone())
            .ok_or_else(|| Error::not_found(format!("staged candidate of plugin `{id}`")))?;
        let manifest = self.read_manifest_at(&self.staged_dir(id, &staged))?;
        let mut review = self.review_of(&manifest);
        review.version = staged.version.clone();
        review.manifest_sha256 = staged.manifest_sha256.clone();
        review.consent_sha256 = staged.consent_sha256(id);
        review.verification = staged.verification.clone();
        review.publisher_change = staged.publisher_change.clone();
        review.reasons = staged.reasons.clone();
        review.staged = true;
        if let Some(record) = state.plugins.get(id) {
            review.removed_restrictions = self.candidate_removals(record, &staged);
        }
        Ok(review)
    }

    /// The manifest of the version of `id` waiting for approval.
    pub async fn candidate_manifest(&self, id: &Identifier) -> Result<Manifest> {
        let state = self.state.lock().await;
        let staged = state
            .plugins
            .get(id)
            .and_then(|record| record.staged.as_ref())
            .ok_or_else(|| Error::not_found(format!("staged candidate of plugin `{id}`")))?;
        self.read_manifest_at(&self.staged_dir(id, staged))
    }

    /// What approving `staged` (beside `record`'s active version) removes: what the staging
    /// recorded against the running version and, for a plugin not in force (disabled), what
    /// it last enforced and the candidate lacks: approving runs it all the same (seventh review
    /// X15). A candidate whose manifest cannot be read lacks all of it.
    /// The structure changes noted while it was not running come last (sixth review W7).
    fn candidate_removals(&self, record: &PluginRecord, staged: &StagedCandidate) -> Vec<String> {
        let mut removed = if record.in_force() {
            restriction::names(&staged.removes)
        } else {
            let lacking = match self.read_manifest_at(&self.staged_dir(&record.id, staged)) {
                Ok(manifest) => restriction::removed(
                    &self.stub_material(record),
                    &self.restrictions_with(&manifest, &manifest.requested()).0,
                ),
                Err(_) => self.stub_material(record),
            };
            restriction::names(&restriction::union([
                staged.removes.as_slice(),
                lacking.as_slice(),
            ]))
        };
        removed.extend(record.structure_notes.iter().cloned());
        removed
    }

    /// Record a change to the content structure of `entity_type` — to its subtype `subtype`
    /// (renamed, deleted, or a field of it deleted), described by `change` — against every
    /// installed plugin whose restrictions are not in force now but would restrict that subtype
    /// once it runs: at type level (`entity.<type>.<event>`, which receives every subtype and may
    /// branch on its name or fields) or scoped to the subtype by name. That is a disabled plugin
    /// (what it last enforced, or what its version restricts with what it requests) or a staged
    /// candidate. Enabling or approving it then lists the change among what it removes
    /// ([`PluginReview::removed_restrictions`]), for an administrator to acknowledge (sixth
    /// review W7). Plugins whose restrictions are in force are the kernel's to refuse the change
    /// for ([`type_restrictors`](Self::type_restrictors),
    /// [`subtype_subscribers`](Self::subtype_subscribers)). Returns each plugin noted, with the
    /// restriction hooks concerned.
    pub async fn note_structure_change(
        &self,
        entity_type: &str,
        subtype: &str,
        change: &str,
    ) -> Result<Vec<SubtypeBinding>> {
        let mut state = self.state.lock().await;
        let concerned = self.dormant_concerns(&state, entity_type, subtype);
        let mut next = state.clone();
        for binding in &concerned {
            let note = format!(
                "{change} while this plugin was not running: its restriction hooks ({}) may no \
                 longer apply as reviewed",
                binding.restrictions.join(", ")
            );
            if let Some(saved) = next.plugins.get_mut(&binding.id)
                && !saved.structure_notes.contains(&note)
            {
                saved.structure_notes.push(note);
            }
        }
        if next != *state {
            self.persist(&state, &next).await?;
            *state = next;
        }
        Ok(concerned)
    }

    /// The installed plugins whose restrictions are not in force now but would restrict subtype
    /// `subtype` of `entity_type` once they run (at type level, or scoped to the subtype by
    /// name): what [`note_structure_change`](Self::note_structure_change) records a change
    /// against, without recording anything (for a warning, or a dry run).
    pub async fn dormant_restrictors(
        &self,
        entity_type: &str,
        subtype: &str,
    ) -> Result<Vec<SubtypeBinding>> {
        let state = self.state.lock().await;
        Ok(self.dormant_concerns(&state, entity_type, subtype))
    }

    fn dormant_concerns(
        &self,
        state: &PluginState,
        entity_type: &str,
        subtype: &str,
    ) -> Vec<SubtypeBinding> {
        let relevant = |hook: &str| {
            let segments: Vec<&str> = hook.split('.').collect();
            segments.len() >= 3
                && segments[0] == "entity"
                && segments[1] == entity_type
                && (segments.len() == 3 || segments[2] == subtype)
        };
        let mut concerned = Vec::new();
        for record in state.plugins.values() {
            // What would run once it is enabled (a plugin in force runs now: not concerned),
            // and a staged candidate, which never runs before it is approved.
            let mut restrictions = Vec::new();
            if !record.in_force() {
                restrictions = self.stub_material(record);
                if let Ok(manifest) = self.read_manifest(record) {
                    let (own, _) = self.restrictions_with(&manifest, &manifest.requested());
                    restrictions = restriction::union([restrictions.as_slice(), own.as_slice()]);
                }
            }
            let mut state_of = BindingState::Disabled;
            if let Some(staged) = &record.staged
                && let Ok(manifest) = self.read_manifest_at(&self.staged_dir(&record.id, staged))
            {
                let (candidate, _) = self.restrictions_with(&manifest, &manifest.requested());
                if candidate.iter().any(|hook| relevant(&hook.hook)) {
                    state_of = BindingState::Staged;
                }
                restrictions = restriction::union([restrictions.as_slice(), candidate.as_slice()]);
            }
            let hooks: Vec<String> = restriction::names(&restrictions)
                .into_iter()
                .filter(|hook| relevant(hook))
                .collect();
            if hooks.is_empty() {
                continue;
            }
            concerned.push(SubtypeBinding {
                id: record.id.clone(),
                version: record.version.clone(),
                state: state_of,
                hooks: hooks.clone(),
                restrictions: hooks,
            });
        }
        concerned
    }

    /// The structure changes noted against plugin `id` while it was not running
    /// ([`note_structure_change`](Self::note_structure_change)): what running it again needs
    /// acknowledged.
    pub async fn structure_notes(&self, id: &Identifier) -> Result<Vec<String>> {
        let state = self.state.lock().await;
        let record = state
            .plugins
            .get(id)
            .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
        Ok(record.structure_notes.clone())
    }

    fn review_of(&self, manifest: &Manifest) -> PluginReview {
        let requested = manifest.requested();
        let restrictions: Vec<String> = self
            .policy
            .restrictions(
                &manifest.id,
                manifest
                    .hooks
                    .iter()
                    .map(|hook| (hook.name.as_str(), hook.priority)),
                &requested,
            )
            .into_iter()
            .map(|restriction| restriction.hook)
            .collect();
        let security_critical = manifest.security_critical || !restrictions.is_empty();
        PluginReview {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            description: manifest.description.clone(),
            author: manifest.author.clone(),
            version: manifest.version.clone(),
            manifest_sha256: String::new(),
            consent_sha256: String::new(),
            verification: Verification::Unsigned,
            publisher_change: None,
            capabilities: manifest
                .capabilities
                .iter()
                .map(|capability| CapabilityReview {
                    capability: capability.clone(),
                    description: capability.description(),
                    sensitive: capability.is_sensitive(),
                    weight: capability.weight(),
                })
                .collect(),
            hooks: self.policy.review(
                &manifest.id,
                manifest.hooks.iter().map(|hook| hook.name.as_str()),
                &requested,
            ),
            routes: manifest.routes.clone(),
            declarations: manifest.declarations(),
            records: (
                manifest.records.len(),
                manifest
                    .records
                    .values()
                    .filter(|collection| collection.not_personal.is_none())
                    .count(),
            ),
            permissions: manifest.permissions.clone(),
            deprecations: manifest.deprecations(),
            reasons: Vec::new(),
            staged: false,
            security_critical,
            disable_warning: security_critical.then(|| {
                if restrictions.is_empty() {
                    "This plugin declares itself security-critical: review what disabling \
                     or uninstalling it changes before doing so."
                        .to_owned()
                } else {
                    format!(
                        "Disabling or uninstalling this plugin removes these restrictions: \
                         {}. While it is enabled but not running they deny in its place.",
                        restrictions.join(", ")
                    )
                }
            }),
            restrictions,
            removed_restrictions: Vec::new(),
        }
    }

    /// The manifest and the grant of a running plugin.
    pub(crate) fn running(
        &self,
        id: &Identifier,
    ) -> Result<(Arc<Manifest>, Arc<BTreeSet<Capability>>)> {
        let plugin = self.active_plugin(id)?;
        let granted = Arc::clone(&plugin.invoker.context.granted);
        Ok((Arc::new(plugin.manifest.clone()), granted))
    }

    fn active_plugin(&self, id: &Identifier) -> Result<Arc<ActivePlugin>> {
        self.slots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .and_then(|slot| slot.current())
            .ok_or_else(|| Error::not_found(format!("enabled plugin `{id}`")))
    }

    /// The dependency graph of the installed plugins (active versions).
    fn graph(&self, state: &PluginState) -> deps::Graph {
        state
            .plugins
            .values()
            .filter_map(|record| match self.read_manifest(record) {
                Ok(manifest) => Some((
                    record.id.clone(),
                    deps::Node {
                        version: record.version.clone(),
                        enabled: record.status == PluginStatus::Enabled,
                        dependencies: manifest.dependencies,
                    },
                )),
                Err(error) => {
                    tracing::warn!(plugin = %record.id, %error, "manifest unreadable");
                    None
                }
            })
            .collect()
    }

    /// Whether `candidate` may become the active version of `id`. Cycles and the
    /// candidate's own unmet dependencies refuse the change; an enabled dependent whose
    /// range the candidate leaves does not: it is returned, to be suspended into review
    /// (together with whatever depends on it in turn).
    fn replacement(
        &self,
        state: &PluginState,
        id: &Identifier,
        candidate: deps::Node,
        action: &str,
    ) -> Result<Suspensions> {
        let graph = self.graph(state);
        let Err(problems) = deps::check_replace(&graph, id, candidate.clone()) else {
            return Ok(Suspensions::new());
        };
        let (out_of_range, refusing): (Vec<deps::Problem>, Vec<deps::Problem>) =
            problems.into_iter().partition(|problem| {
                candidate.enabled && matches!(problem, deps::Problem::BreaksDependent { .. })
            });
        if !refusing.is_empty() {
            return Err(deps::to_error(id, action, &refusing));
        }
        let mut suspended: Suspensions = out_of_range
            .into_iter()
            .filter_map(|problem| match problem {
                deps::Problem::BreaksDependent {
                    dependent,
                    requirement,
                } => Some((
                    dependent,
                    format!(
                        "requires `{id}` {requirement}, but {} became the active version",
                        candidate.version
                    ),
                )),
                _ => None,
            })
            .collect();
        // Whatever depends on a suspended plugin cannot keep running either.
        loop {
            let stopped: BTreeSet<Identifier> = suspended
                .iter()
                .map(|(dependent, _)| dependent.clone())
                .collect();
            let more: Suspensions = graph
                .iter()
                .filter(|(other, node)| node.enabled && !stopped.contains(*other) && *other != id)
                .filter_map(|(other, node)| {
                    node.dependencies
                        .keys()
                        .find(|dependency| stopped.contains(*dependency))
                        .map(|dependency| {
                            (
                                other.clone(),
                                format!("requires `{dependency}`, which needs review"),
                            )
                        })
                })
                .collect();
            if more.is_empty() {
                break;
            }
            suspended.extend(more);
        }
        for (dependent, reason) in &suspended {
            tracing::warn!(plugin = %dependent, %reason, "dependent suspended into review");
        }
        Ok(suspended)
    }

    /// Prepare `record`'s version from `package` (whose files were checked) so it can be
    /// swapped in: compile, check the interface, the grant, the hook subscriptions and
    /// the permissions, and build its invoker. Changes nothing that is running.
    fn prepare(&self, record: &PluginRecord, package: Package) -> Result<Prepared> {
        let (compiled, artifact) = self.compile_checked(&package, record.artifact.as_ref())?;
        let assets = if record.contents_sha256.is_some() {
            package.asset_digests()
        } else {
            BTreeMap::new()
        };
        let manifest = package.manifest;
        for permission in manifest.external_route_permissions() {
            if !self.services.permissions.contains(permission) {
                return Err(Error::invalid(
                    "routes",
                    msg!("plugin-route-permission-missing", id = permission),
                ));
            }
        }
        let missing: Vec<String> = manifest
            .requested()
            .difference(&record.granted)
            .map(ToString::to_string)
            .collect();
        if !missing.is_empty() {
            return Err(Error::access_denied(format!(
                "required capabilities not granted: {}",
                missing.join(", ")
            )));
        }
        self.policy.check(
            &record.id,
            manifest.hooks.iter().map(|hook| hook.name.as_str()),
            &record.granted,
        )?;
        let provider = provider_for(&record.id);
        let permissions = manifest.declared_permissions();
        for permission in &permissions {
            if let Some(existing) = self.services.permissions.get(&permission.id)
                && existing.provider != provider
            {
                return Err(Error::conflict(format!(
                    "permission `{}` is already declared by `{}`",
                    permission.id, existing.provider
                )));
            }
        }
        let classes = manifest
            .hooks
            .iter()
            .filter_map(|hook| match self.policy.classify(&record.id, &hook.name) {
                Classification::Class(class) => Some((hook.name.clone(), class)),
                _ => None,
            })
            .collect();
        let context = CallContext {
            seat: None,
            plugin: record.id.clone(),
            granted: Arc::new(record.granted.clone()),
            host: SchemaHost::wrap(self.services.host.clone(), &manifest),
            limits: self.limits,
            declared: Arc::new(manifest.declared()),
            origin: Origin::default(),
        };
        let invoker = Arc::new(Invoker {
            runtime: self.services.runtime.clone(),
            compiled,
            context,
            policy: self.policy.clone(),
            site: self.site.clone(),
            guard: self.site.guard(&record.id),
            classes,
            scope: format!(
                "{}@{}#{}",
                record.id,
                record.version,
                record.contents_sha256.clone().unwrap_or_else(|| format!(
                    "{}:{}",
                    record.manifest_sha256, record.component_sha256
                ))
            ),
            probation: std::sync::OnceLock::new(),
        });
        let (restrictions, security_critical) = self.restrictions_with(&manifest, &record.granted);
        Ok(Prepared {
            active: Arc::new(ActivePlugin {
                manifest,
                invoker,
                assets,
            }),
            permissions,
            artifact,
            restrictions,
            security_critical,
        })
    }

    /// Swap a prepared version in: register what it adds (hooks answer through the slot,
    /// so a registration made early passes payloads through until the swap), swap the
    /// slot — the one step at which the running version changes — then drop what it no
    /// longer declares. Hooks are never absent and never answered by two versions.
    fn commit(&self, id: &Identifier, prepared: Prepared) -> Result<Committed> {
        let provider = provider_for(id);
        let slot = self
            .slots
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.clone())
            .or_default()
            .clone();
        let previous = slot.current();
        let previous_permissions = previous
            .as_ref()
            .map(|active| active.manifest.declared_permissions())
            .unwrap_or_default();
        self.swap_permissions(&provider, &previous_permissions, &prepared.permissions)?;
        let wanted: Vec<(String, i32)> = prepared
            .active
            .manifest
            .hooks
            .iter()
            .map(|hook| (hook.name.clone(), hook.priority))
            .collect();
        let mut registered = slot
            .registered
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (hook, priority) in &wanted {
            if !registered
                .iter()
                .any(|(known, at, _)| known == hook && at == priority)
            {
                let handler: Arc<dyn HookHandler> = Arc::new(SlotHook {
                    slot: Arc::downgrade(&slot),
                    hook: hook.clone(),
                    priority: *priority,
                });
                self.services.hooks.register(
                    hook.clone(),
                    provider.clone(),
                    *priority,
                    handler.clone(),
                );
                registered.push((hook.clone(), *priority, handler));
            }
        }
        // On probation the replaced version may be swapped back in at once: the
        // registrations only it had are kept aside, to be registered again if it is.
        let probation = prepared.active.invoker.probation.get().cloned();
        slot.swap(Some(prepared.active));
        // Decisions cached for the replaced version (or grant) no longer hold.
        self.site.forget_decisions(id);
        let (kept, stale): (Vec<_>, Vec<_>) = std::mem::take(&mut *registered)
            .into_iter()
            .partition(|(hook, priority, _)| {
                wanted
                    .iter()
                    .any(|(known, at)| known == hook && at == priority)
            });
        *registered = kept;
        if let Some(probation) = probation {
            probation.keep_aside(provider.clone(), self.services.hooks.clone(), stale.clone());
        }
        let stale: Vec<Arc<dyn HookHandler>> =
            stale.into_iter().map(|(_, _, handler)| handler).collect();
        self.services.hooks.remove_handlers(&provider, &stale);
        Ok(Committed {
            id: id.clone(),
            previous,
        })
    }

    /// Put back what a commit replaced (the state could not be saved).
    fn revert(&self, committed: Committed) {
        match committed.previous {
            Some(previous) => {
                let prepared = Prepared {
                    permissions: previous.manifest.declared_permissions(),
                    active: previous,
                    artifact: None,
                    restrictions: Vec::new(),
                    security_critical: false,
                };
                if let Err(error) = self.commit(&committed.id, prepared) {
                    tracing::error!(plugin = %committed.id, %error, "could not restore the replaced version");
                }
            }
            None => self.stop(&committed.id),
        }
    }

    /// Register `new` permissions for `provider` in place of `old`. On failure the old
    /// ones are restored and the error returned. Permissions only `old` declared are
    /// removed (briefly absent, which refuses rather than grants).
    fn swap_permissions(
        &self,
        provider: &str,
        old: &[Permission],
        new: &[Permission],
    ) -> Result<()> {
        let registry = &self.services.permissions;
        let registered = new
            .iter()
            .cloned()
            .try_for_each(|permission| registry.register(permission));
        if let Err(error) = registered {
            registry.remove_provider(provider);
            for permission in old.iter().cloned() {
                if let Err(error) = registry.register(permission) {
                    tracing::error!(provider, %error, "could not restore a permission");
                }
            }
            return Err(error);
        }
        if old
            .iter()
            .any(|gone| !new.iter().any(|kept| kept.id == gone.id))
        {
            registry.remove_provider(provider);
            for permission in new.iter().cloned() {
                if let Err(error) = registry.register(permission) {
                    tracing::error!(provider, %error, "could not register a permission");
                }
            }
        }
        Ok(())
    }

    /// Stop plugin `id`: empty its slot, unregister its hooks and permissions.
    fn stop(&self, id: &Identifier) {
        let provider = provider_for(id);
        if let Some(slot) = self
            .slots
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id)
        {
            slot.swap(None);
        }
        self.services.hooks.remove_provider(&provider);
        self.services.permissions.remove_provider(&provider);
        // Its admission state (breaker, budget, counters) is kept on purpose; only its
        // cached decisions go.
        self.site.forget_decisions(id);
    }

    /// Delete the files of versions that are no longer retained (after the state that
    /// forgets them was saved). The shared state is peeked first: a version another
    /// instance still uses (active, previous, retained or staged) is never deleted.
    async fn discard(&self, state: &PluginState, id: &Identifier, versions: &[RetainedVersion]) {
        for retained in versions {
            let dir = self.version_dir(id, &retained.version);
            if self.in_use(id, &dir).await {
                tracing::warn!(plugin = %id, version = %retained.version, "version still in use in the shared state; kept");
                continue;
            }
            if let Err(error) = tokio::fs::remove_dir_all(&dir).await {
                tracing::warn!(plugin = %id, version = %retained.version, %error, "could not remove old version");
            } else {
                tracing::info!(plugin = %id, version = %retained.version, "old version removed");
            }
        }
        self.forget_artifacts(state, versions);
    }

    /// Drop a staged candidate's files (a new upload's; a retained version's stay).
    async fn discard_candidate(
        &self,
        state: &PluginState,
        id: &Identifier,
        staged: &StagedCandidate,
    ) {
        if !staged.retained {
            self.remove_unused_dir(id, &self.staged_dir(id, staged))
                .await;
            self.forget_artifacts(state, &[staged_as_retained(staged)]);
        }
    }

    /// Remove `dir` unless the shared state uses it.
    async fn remove_unused_dir(&self, id: &Identifier, dir: &Path) {
        if !self.in_use(id, dir).await
            && let Err(error) = tokio::fs::remove_dir_all(dir).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(plugin = %id, dir = %dir.display(), %error, "could not remove plugin files");
        }
    }

    /// Drop compile-cache entries of `versions` that no remaining record vouches for.
    fn forget_artifacts(&self, state: &PluginState, versions: &[RetainedVersion]) {
        let in_use: BTreeSet<&CachedArtifact> = state
            .plugins
            .values()
            .flat_map(|record| {
                record
                    .retained
                    .iter()
                    .filter_map(|retained| retained.artifact.as_ref())
                    .chain(record.artifact.as_ref())
                    .chain(
                        record
                            .staged
                            .as_ref()
                            .and_then(|staged| staged.artifact.as_ref()),
                    )
            })
            .collect();
        for artifact in versions
            .iter()
            .filter_map(|retained| retained.artifact.as_ref())
        {
            if !in_use.contains(artifact) {
                self.services.runtime.forget_artifact(artifact);
            }
        }
    }

    fn version_dir(&self, id: &Identifier, version: &semver::Version) -> PathBuf {
        // `Identifier` and semver (`[0-9A-Za-z.+-]`) cannot form a path traversal.
        self.dir.join(id.as_str()).join(version.to_string())
    }

    /// Where a staged candidate's files are: its own candidate directory for a new upload
    /// (so it can never occupy, or squat, a version directory), the version directory for
    /// a retained version.
    fn staged_dir(&self, id: &Identifier, staged: &StagedCandidate) -> PathBuf {
        if staged.retained {
            return self.version_dir(id, &staged.version);
        }
        let digest: String = staged.contents_sha256.chars().take(16).collect();
        self.dir
            .join(id.as_str())
            .join(format!(".candidate-{}-{digest}", staged.version))
    }

    /// Every directory `record` keeps on disk.
    fn dirs_of(&self, record: &PluginRecord) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = record
            .installed_versions()
            .into_iter()
            .map(|version| self.version_dir(&record.id, version))
            .collect();
        if let Some(staged) = &record.staged {
            dirs.push(self.staged_dir(&record.id, staged));
        }
        dirs
    }

    /// Whether the *shared* state (peeked, never adopted) has plugin `id`, or cannot be
    /// read (then nothing may be deleted).
    async fn installed_in_shared_state(&self, id: &Identifier) -> bool {
        match self.services.state.peek().await {
            Ok(state) => state.plugins.contains_key(id),
            Err(error) => {
                tracing::warn!(%error, "could not peek at the shared plugin state");
                true
            }
        }
    }

    /// Whether the shared state (peeked, never adopted: see [`PluginStateStore::peek`])
    /// still uses `dir` of plugin `id`, or cannot be read: such a directory must not be
    /// deleted or replaced. This is the only way the manager reads the shared state
    /// besides [`open`](Self::open), so it can never advance a store's revision cursor
    /// past a revision this manager has not adopted.
    async fn in_use(&self, id: &Identifier, dir: &Path) -> bool {
        match self.services.state.peek().await {
            Ok(state) => state
                .plugins
                .get(id)
                .is_some_and(|record| self.dirs_of(record).iter().any(|used| used == dir)),
            Err(error) => {
                tracing::warn!(%error, "could not peek at the shared plugin state");
                true
            }
        }
    }

    /// Unpack into a staging directory beside `target`, then rename into place. A
    /// directory already at the target is replaced only if the shared state does not use
    /// it (it is then a leftover of an interrupted install); if another instance installed
    /// it meanwhile the install is refused instead.
    async fn write_atomically(
        &self,
        id: &Identifier,
        package: &Package,
        target: &Path,
    ) -> Result<()> {
        if tokio::fs::metadata(target).await.is_ok() && self.in_use(id, target).await {
            return Err(Error::conflict(format!(
                "plugin `{id}` {} is already installed (by another instance sharing the \
                 plugin directory?); reload and try again",
                package.manifest.version
            )));
        }
        let parent = target
            .parent()
            .ok_or_else(|| Error::internal("plugin directory has no parent"))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(Error::storage)?;
        let suffix: u64 = rand::random();
        let staging = parent.join(format!(".staging-{suffix:016x}"));
        tokio::fs::create_dir(&staging)
            .await
            .map_err(Error::storage)?;
        let written = {
            let package = package.clone();
            let staging = staging.clone();
            tokio::task::spawn_blocking(move || package.write_to(&staging))
                .await
                .map_err(Error::internal)
                .and_then(|result| result)
        };
        if let Err(error) = written {
            let _ = tokio::fs::remove_dir_all(&staging).await;
            return Err(error);
        }
        if tokio::fs::metadata(target).await.is_ok() {
            tokio::fs::remove_dir_all(target)
                .await
                .map_err(Error::storage)?;
        }
        if let Err(error) = tokio::fs::rename(&staging, target).await {
            let _ = tokio::fs::remove_dir_all(&staging).await;
            return Err(Error::storage(format!(
                "could not install plugin files: {error}"
            )));
        }
        Ok(())
    }

    /// Move an approved candidate's directory to its version directory.
    async fn move_into_place(&self, id: &Identifier, from: &Path, to: &Path) -> Result<()> {
        if tokio::fs::metadata(to).await.is_ok() {
            if self.in_use(id, to).await {
                return Err(Error::conflict(format!(
                    "plugin `{id}` already has files at {} in use",
                    to.display()
                )));
            }
            tokio::fs::remove_dir_all(to)
                .await
                .map_err(Error::storage)?;
        }
        tokio::fs::rename(from, to)
            .await
            .map_err(|error| Error::storage(format!("could not install plugin files: {error}")))
    }

    /// Read the active version's files and check them against the recorded digests.
    fn load_package(&self, record: &PluginRecord) -> Result<Package> {
        self.load_version(
            &record.id,
            &record.version,
            &record.manifest_sha256,
            &record.component_sha256,
            record.contents_sha256.as_deref(),
        )
    }

    /// Read one installed version and check it against the digests recorded at install
    /// (the whole package, assets and SBOM included, when a package digest was recorded).
    fn load_version(
        &self,
        id: &Identifier,
        version: &semver::Version,
        manifest_sha256: &str,
        component_sha256: &str,
        contents_sha256: Option<&str>,
    ) -> Result<Package> {
        self.load_from(
            &self.version_dir(id, version),
            id,
            version,
            manifest_sha256,
            component_sha256,
            contents_sha256,
        )
    }

    fn load_from(
        &self,
        dir: &Path,
        id: &Identifier,
        version: &semver::Version,
        manifest_sha256: &str,
        component_sha256: &str,
        contents_sha256: Option<&str>,
    ) -> Result<Package> {
        let package = Package::from_dir(dir)?;
        let (manifest_digest, component_digest) = package.digests();
        if manifest_digest != manifest_sha256
            || component_digest != component_sha256
            || contents_sha256.is_some_and(|expected| {
                // `<manifest>:<component>`: a version recorded before package digests.
                if expected.contains(':') {
                    expected != format!("{manifest_digest}:{component_digest}")
                } else {
                    expected != package.contents_digest()
                }
            })
        {
            return Err(Error::plugin(format!(
                "installed files of plugin `{id}` {version} were modified after installation"
            )));
        }
        if &package.manifest.id != id || &package.manifest.version != version {
            return Err(Error::plugin(format!(
                "installed manifest of plugin `{id}` {version} does not match its record"
            )));
        }
        Ok(package)
    }

    /// Refuse `package` when its id is installed as another kind of package (thirteenth review
    /// D6): compared with the recorded kind and, when it can be read, the running manifest's.
    /// An unreadable manifest never makes the check pass — the record still answers.
    fn check_same_kind(&self, state: &PluginState, package: &Package) -> Result<()> {
        let Some(previous) = state.plugins.get(&package.manifest.id) else {
            return Ok(());
        };
        let wanted = package.manifest.kind;
        let running = self
            .read_manifest(previous)
            .ok()
            .map(|manifest| manifest.kind);
        for kind in std::iter::once(previous.kind).chain(running) {
            if kind != wanted {
                return Err(Error::conflict(format!(
                    "`{}` is installed as a {}; a {} package cannot replace it",
                    package.manifest.id,
                    kind.as_str(),
                    wanted.as_str()
                )));
            }
        }
        Ok(())
    }

    /// The kind a record of `package` holds, taken from the verified package itself and never
    /// copied from an older record (thirteenth review D6); a package of another kind than
    /// `record` is refused.
    fn kind_of(record: &PluginRecord, package: &Package) -> Result<crate::manifest::PackageKind> {
        let kind = package.manifest.kind;
        if kind != record.kind {
            return Err(Error::conflict(format!(
                "`{}` is installed as a {}; a {} package cannot replace it",
                record.id,
                record.kind.as_str(),
                kind.as_str()
            )));
        }
        Ok(kind)
    }

    fn read_manifest(&self, record: &PluginRecord) -> Result<Manifest> {
        self.read_manifest_at(&self.version_dir(&record.id, &record.version))
    }

    fn read_manifest_at(&self, dir: &Path) -> Result<Manifest> {
        let bytes = std::fs::read(dir.join(MANIFEST_FILE)).map_err(Error::storage)?;
        Manifest::parse(&bytes)
    }

    fn describe(&self, record: &PluginRecord, manifest: Manifest) -> InstalledPlugin {
        let slot = self
            .slots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&record.id)
            .cloned();
        let running = slot.and_then(|slot| slot.current());
        let manifest_critical = self.critical(&manifest);
        InstalledPlugin {
            id: record.id.clone(),
            version: record.version.clone(),
            status: record.status,
            granted: record.granted.clone(),
            verification: record.verification.clone(),
            active: running.is_some(),
            suspended: running
                .is_some_and(|plugin| plugin.invoker.guard.suspended(self.site.now())),
            manifest,
            manifest_sha256: record.manifest_sha256.clone(),
            consent_sha256: record.consent_sha256(),
            publisher_change: record.publisher_change.clone(),
            review_reasons: record.review_reasons.clone(),
            staged: false,
            candidate: record.staged.as_ref().map(|staged| CandidateSummary {
                version: staged.version.clone(),
                verification: staged.verification.clone(),
                manifest_sha256: staged.manifest_sha256.clone(),
                consent_sha256: staged.consent_sha256(&record.id),
                publisher_change: staged.publisher_change.clone(),
                reasons: staged.reasons.clone(),
                retained: staged.retained,
                removed_restrictions: self.candidate_removals(record, staged),
                soak_until: staged.soak_until,
            }),
            error: None,
            security_critical: record.security_critical || manifest_critical,
            held: self.held_reason(record),
        }
    }

    fn describe_candidate(
        &self,
        id: &Identifier,
        staged: &StagedCandidate,
        manifest: Manifest,
    ) -> InstalledPlugin {
        let manifest_critical = self.critical(&manifest);
        InstalledPlugin {
            id: id.clone(),
            version: staged.version.clone(),
            status: PluginStatus::NeedsReview,
            granted: BTreeSet::new(),
            verification: staged.verification.clone(),
            active: false,
            manifest,
            manifest_sha256: staged.manifest_sha256.clone(),
            consent_sha256: staged.consent_sha256(id),
            publisher_change: staged.publisher_change.clone(),
            suspended: false,
            review_reasons: staged.reasons.clone(),
            staged: true,
            candidate: None,
            error: None,
            security_critical: manifest_critical,
            held: None,
        }
    }

    /// What replacing `current`'s active version with `manifest`'s, granted `granted`,
    /// removes from the restrictions it supplies ([`crate::restriction`]). Only a plugin
    /// meant to be enabled supplies any.
    fn weakening(
        &self,
        current: &PluginRecord,
        manifest: &Manifest,
        granted: &BTreeSet<Capability>,
    ) -> Weakening {
        let new = self.policy.restrictions(
            &manifest.id,
            manifest
                .hooks
                .iter()
                .map(|hook| (hook.name.as_str(), hook.priority)),
            granted,
        );
        let old = self.restrictions_of(current);
        let declared = self
            .read_manifest(current)
            .map(|old| old.security_critical)
            .unwrap_or(current.security_critical);
        let in_force = current.status == PluginStatus::Enabled || current.hold.is_some();
        let opens = self
            .read_manifest(current)
            .is_ok_and(|old| restriction::opens_site(&old, manifest));
        Weakening {
            removed: if in_force {
                let gate = opens.then(restriction::site_gate);
                let mut removed = restriction::removed(&old, &new);
                removed.extend(gate);
                removed
            } else {
                Vec::new()
            },
            drops_security_critical: in_force && declared && !manifest.security_critical,
            critical: current.security_critical
                || declared
                || !old.is_empty()
                || manifest.security_critical
                || !new.is_empty(),
        }
    }

    /// Whether `manifest` is security-critical with what it requests.
    fn critical(&self, manifest: &Manifest) -> bool {
        manifest.security_critical
            || !self
                .policy
                .restrictions(
                    &manifest.id,
                    manifest
                        .hooks
                        .iter()
                        .map(|hook| (hook.name.as_str(), hook.priority)),
                    &manifest.requested(),
                )
                .is_empty()
    }

    /// A plugin whose files cannot be read: listed with the error and a placeholder
    /// manifest naming only its id and version.
    fn describe_unreadable(&self, record: &PluginRecord, error: &Error) -> InstalledPlugin {
        let mut manifest = Manifest::new(record.id.clone(), record.version.clone());
        manifest.api_version = String::new();
        let mut described = self.describe(record, manifest);
        described.error = Some(format!("installed files cannot be read: {error}"));
        described
    }

    /// Where a plugin's component lives on disk (for diagnostics).
    pub fn component_path(&self, id: &Identifier, version: &semver::Version) -> PathBuf {
        self.version_dir(id, version).join(COMPONENT_FILE)
    }
}

/// A staged candidate as a retained version (for compile-cache bookkeeping).
fn staged_as_retained(staged: &StagedCandidate) -> RetainedVersion {
    RetainedVersion {
        version: staged.version.clone(),
        status: PluginStatus::NeedsReview,
        granted: BTreeSet::new(),
        verification: staged.verification.clone(),
        manifest_sha256: staged.manifest_sha256.clone(),
        component_sha256: staged.component_sha256.clone(),
        artifact: staged.artifact.clone(),
        contents_sha256: Some(staged.contents_sha256.clone()),
        restrictions: Vec::new(),
    }
}

/// Mark the suspended dependents in `state` as needing review, with the reason, and as
/// *held*: they were running, so their restriction hooks keep denying until an
/// administrator enables, disables or uninstalls them.
fn suspend(state: &mut PluginState, suspensions: &Suspensions) {
    for (dependent, reason) in suspensions {
        if let Some(record) = state.plugins.get_mut(dependent) {
            if record.status == PluginStatus::Enabled || record.hold.is_some() {
                record.hold = Some(reason.clone());
            }
            record.status = PluginStatus::NeedsReview;
            if !record.review_reasons.contains(reason) {
                record.review_reasons.push(reason.clone());
            }
        }
    }
}

/// What the policy's install gate decides for `review` (no gate: [`InstallDecision::Auto`]).
fn gate_decision(policy: &InstallPolicy, review: &InstallReview) -> InstallDecision {
    policy
        .gate
        .as_ref()
        .map_or(InstallDecision::Auto, |gate| gate.0.decide(review))
}

fn refused_by_gate(id: &Identifier) -> Error {
    Error::access_denied(format!(
        "the site's install policy refuses this package of plugin `{id}`"
    ))
}

/// The hooks of `manifest` and the `restrictions` that `selected` keeps (sorted), as a
/// binding of `record` at `version` in `state`; `None` when none is kept.
fn bound(
    record: &PluginRecord,
    version: &semver::Version,
    state: BindingState,
    manifest: Option<&Manifest>,
    restrictions: &[RestrictionHook],
    selected: &dyn Fn(&str) -> bool,
) -> Option<SubtypeBinding> {
    let restrictions: BTreeSet<String> = restriction::names(restrictions)
        .into_iter()
        .filter(|hook| selected(hook))
        .collect();
    let mut hooks = restrictions.clone();
    hooks.extend(
        manifest
            .iter()
            .flat_map(|manifest| manifest.hooks.iter())
            .map(|hook| hook.name.clone())
            .filter(|hook| selected(hook)),
    );
    (!hooks.is_empty()).then(|| SubtypeBinding {
        id: record.id.clone(),
        version: version.clone(),
        state,
        hooks: hooks.into_iter().collect(),
        restrictions: restrictions.into_iter().collect(),
    })
}

/// Nanoseconds since the Unix epoch (orders stagings).
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        })
}

/// `granted` must be exactly what `manifest` requests.
fn check_grant(manifest: &Manifest, granted: &BTreeSet<Capability>) -> Result<()> {
    let requested = manifest.requested();
    let unrequested: Vec<String> = granted
        .difference(&requested)
        .map(ToString::to_string)
        .collect();
    if !unrequested.is_empty() {
        return Err(Error::invalid(
            "granted",
            msg!(
                "plugin-grant-unrequested",
                capabilities = unrequested.join(", ")
            ),
        ));
    }
    let missing: Vec<String> = requested
        .difference(granted)
        .map(ToString::to_string)
        .collect();
    if !missing.is_empty() {
        return Err(Error::invalid(
            "granted",
            msg!("plugin-grant-missing", capabilities = missing.join(", ")),
        ));
    }
    Ok(())
}

fn publisher_reason(change: &PublisherChange) -> String {
    format!(
        "signed by another publisher key ({}) than the one pinned for this plugin ({})",
        change.current.as_deref().unwrap_or("unsigned"),
        change.previous.as_deref().unwrap_or("unsigned")
    )
}

/// The route of `manifest` among those that `serves` names that answers `request` on `path`, if
/// whoever asks may use it.
fn admitted<'a>(
    manifest: &'a Manifest,
    request: &PluginRequest,
    path: &str,
    serves: impl Fn(&Route) -> bool,
) -> Result<&'a Route> {
    let route = Method::parse(&request.method)
        .and_then(|method| {
            let mut routes = manifest.routes.iter();
            routes.find(|route| serves(route) && route.matches(method, path))
        })
        .ok_or_else(|| Error::not_found("page"))?;
    if route.signed_in && request.principal.user_id.is_none() {
        return Err(Error::Unauthenticated);
    }
    // Only a public route may have none (the manifest's rules).
    let open = route.permission.is_empty() && !route.audience.is_admin();
    if open || request.principal.permissions.contains(&route.permission) {
        return Ok(route);
    }
    Err(if request.principal.user_id.is_none() {
        Error::Unauthenticated
    } else {
        Error::access_denied(format!("requires `{}`", route.permission))
    })
}

/// Refuse a component whose interface version differs from its manifest's `api_version`.
fn check_interface(compiled: &CompiledPlugin, manifest: &Manifest) -> Result<()> {
    let declared = manifest.interface()?;
    if compiled.interface() != declared {
        return Err(Error::invalid(
            "api_version",
            msg!(
                "plugin-interface-mismatch",
                api_version = manifest.api_version.as_str(),
                declared = declared.to_string(),
                built = compiled.interface().to_string()
            ),
        ));
    }
    Ok(())
}

/// Drop retained versions beyond the newest `keep` installed ones, never the active or the
/// previous-active version. Returns what was dropped.
fn prune(record: &mut PluginRecord, keep: usize) -> Vec<RetainedVersion> {
    let newest: BTreeSet<semver::Version> = record
        .installed_versions()
        .into_iter()
        .rev()
        .take(keep.max(1))
        .cloned()
        .collect();
    let previous = record.previous.clone();
    let (kept, dropped): (Vec<RetainedVersion>, Vec<RetainedVersion>) =
        std::mem::take(&mut record.retained)
            .into_iter()
            .partition(|retained| {
                newest.contains(&retained.version) || previous.as_ref() == Some(&retained.version)
            });
    record.retained = kept;
    dropped
}

/// Whether `package` (verified as `verification`) is signed by another key than the one pinned
/// for its id in `state`, with no valid rotation from it: compiling it is charged to the signer's
/// compile budget ([`PluginManager::compile_is_budgeted`]).
fn foreign_signer(state: &PluginState, package: &Package, verification: &Verification) -> bool {
    let id = &package.manifest.id;
    state
        .publishers
        .get(id)
        .and_then(|ledger| ledger.pinned().map(|key| key.map(str::to_owned)))
        .is_some_and(|pinned| {
            publisher_change(
                id,
                pinned.as_deref(),
                verification.key(),
                package.rotation(),
            )
            .is_some()
        })
}

/// The publisher change between a version signed with `previous` and one signed with
/// `current` (hex keys; `None`: unsigned), unless the keys match or `rotation` validly
/// hands the plugin over from `previous` to `current`.
fn publisher_change(
    id: &Identifier,
    previous: Option<&str>,
    current: Option<&str>,
    rotation: Option<&crate::package::RotationStatement>,
) -> Option<PublisherChange> {
    let same = match (previous, current) {
        (Some(previous), Some(current)) => {
            previous.eq_ignore_ascii_case(current)
                || rotation.is_some_and(|rotation| rotation.hands_over(id, previous, current))
        }
        (None, None) => true,
        _ => false,
    };
    (!same).then(|| PublisherChange {
        previous: previous.map(str::to_owned),
        current: current.map(str::to_owned),
    })
}

/// What `new` declares that `old` did not: hooks, routes, permissions and required
/// settings without a default (capabilities are compared against the grant separately).
fn widened_surface(old: &Manifest, new: &Manifest) -> Vec<String> {
    let mut changes = Vec::new();
    // A theme's stylesheets, fonts, zones and options are its surface: one it did not have
    // waits for review (changed contents of files it had pass the same checks at every
    // compile).
    if let Some(theme) = &new.theme {
        changes.extend(theme.added_since(old.theme.as_ref()));
    }
    for (key, field) in &new.config {
        let was_required = old
            .config
            .get(key)
            .is_some_and(|old| old.required && old.default.is_none());
        if field.required && field.default.is_none() && !was_required {
            changes.push(format!("required setting `{key}`"));
        }
    }
    for hook in &new.hooks {
        if !old.hooks.iter().any(|h| h.name == hook.name) {
            changes.push(format!("hook `{}`", hook.name));
        }
    }
    for route in &new.routes {
        if !old.routes.iter().any(|before| before.serves_as(route)) {
            changes.push(format!("route `{} {}`", route.method, route.path));
        }
    }
    changes.extend(new.declared_since(old));
    for permission in &new.permissions {
        if !old
            .permissions
            .iter()
            .any(|p| p.id == permission.id && p.restricted == permission.restricted)
        {
            changes.push(format!("permission `{}`", permission.id));
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_matrix() {
        let id = Identifier::new("x").expect("valid");
        let strict = InstallPolicy::default();
        let lax = InstallPolicy {
            allow_unsigned: true,
            ..InstallPolicy::default()
        };
        let trusted = Verification::Trusted { key: "k".into() };
        let untrusted = Verification::UntrustedKey { key: "k".into() };
        let invalid = Verification::Invalid {
            reason: "bad".into(),
        };
        assert!(strict.check(&id, &trusted).is_ok());
        assert!(strict.check(&id, &untrusted).is_err());
        assert!(strict.check(&id, &Verification::Unsigned).is_err());
        assert!(strict.check(&id, &invalid).is_err());
        assert!(lax.check(&id, &untrusted).is_ok());
        assert!(lax.check(&id, &Verification::Unsigned).is_ok());
        assert!(lax.check(&id, &invalid).is_err());
        // A revoked key is refused even when unsigned packages are allowed.
        let revoking = InstallPolicy {
            revoked_keys: vec![" K ".into()],
            ..lax.clone()
        };
        assert!(revoking.check(&id, &untrusted).is_err());
        assert!(revoking.check(&id, &trusted).is_err());
        assert!(revoking.check(&id, &Verification::Unsigned).is_ok());
        assert_eq!(
            format!("{:?}", InstallGateRef(Arc::new(Always))),
            "InstallGate"
        );
        let gate = InstallGateRef(Arc::new(Always));
        assert_eq!(gate, gate.clone());
        assert_ne!(gate, InstallGateRef(Arc::new(Always)));
    }

    struct Always;

    impl InstallGate for Always {
        fn decide(&self, _: &InstallReview) -> InstallDecision {
            InstallDecision::Auto
        }
    }

    #[test]
    fn trusted_keys_can_be_scoped_to_id_prefixes() {
        let [aa, bb, cc] = ["a", "b", "c"].map(|digit| digit.repeat(64));
        let policy = InstallPolicy {
            trusted_keys: vec![
                format!(" {aa} "),
                format!("{bb}@acme_"),
                format!("{} @ other", cc.to_ascii_uppercase()),
            ],
            ..InstallPolicy::default()
        };
        assert!(policy.validate().is_ok());
        let keys = |id: &str| policy.keys_for(&Identifier::new(id).expect("valid"));
        assert_eq!(keys("acme_forms"), [aa.as_str(), bb.as_str()]);
        assert_eq!(keys("other_thing"), [aa.as_str(), cc.as_str()]);
        assert_eq!(keys("other"), [aa.as_str(), cc.as_str()], "the id itself");
        assert_eq!(
            keys("otherwise"),
            [aa.as_str()],
            "a segment boundary, not a string prefix"
        );
        assert_eq!(keys("hello"), [aa.as_str()]);
        // `acme` itself is outside `acme_`.
        assert_eq!(keys("acme"), [aa.as_str()]);
        // Malformed entries trust nothing and are refused at settings load.
        for bad in [
            format!("{aa}@"),
            format!("{aa}@ "),
            format!("{aa}@Acme"),
            format!("{aa}@1x"),
            "aa".to_owned(),
            format!("{aa}0"),
            format!("{}@x", "g".repeat(64)),
        ] {
            let policy = InstallPolicy {
                trusted_keys: vec![bad.clone()],
                ..InstallPolicy::default()
            };
            assert!(
                policy
                    .keys_for(&Identifier::new("x").expect("valid"))
                    .is_empty(),
                "{bad}"
            );
            assert!(policy.validate().is_err(), "{bad}");
        }
        let settings = PluginSettings {
            trusted_keys: vec![format!("{aa}@")],
            ..PluginSettings::default()
        };
        assert!(InstallPolicy::try_from_settings(&settings).is_err());
    }
}
