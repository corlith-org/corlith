//! Persistent record of installed plugins: version, status and granted capabilities.
//!
//! The manager reads and writes it through [`PluginStateStore`]; [`JsonFileStateStore`] is
//! the file-based implementation shipped here (the kernel may provide a database one).
//!
//! Besides the installed plugins, the state keeps one append-only [`PublisherLedger`] per
//! plugin id: the publisher key pinned for that id and every manifest digest seen with
//! it. The ledger is never removed (not by an upgrade, a rollback or an uninstall), so a
//! pin cannot be shed by uninstalling a plugin and installing someone else's package
//! under its id.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result, msg};
use serde::{Deserialize, Serialize};

use crate::capability::Capability;
use crate::hook_policy::RestrictionHook;
use crate::package::Verification;
use crate::runtime::CachedArtifact;

/// Lifecycle status of an installed plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStatus {
    /// Installed, not running.
    Disabled,
    /// Running with its granted capabilities.
    Enabled,
    /// An upgrade requested capabilities beyond the previous grant; an administrator must
    /// review and enable it again.
    NeedsReview,
}

/// What is remembered about one installed plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginRecord {
    pub id: Identifier,
    pub version: semver::Version,
    pub status: PluginStatus,
    pub granted: BTreeSet<Capability>,
    pub verification: Verification,
    /// SHA-256 of `plugin.toml` and `plugin.wasm` at install time; the files on disk are
    /// checked against these before the plugin is loaded.
    pub manifest_sha256: String,
    pub component_sha256: String,
    /// The compiled-code cache entry this record vouches for. Only an entry whose digest
    /// matches is ever handed to wasmtime; anything else is recompiled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<CachedArtifact>,
    /// The version that was active before this one: the target of a rollback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<semver::Version>,
    /// The other versions kept on disk (`<dir>/<id>/<version>/`), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained: Vec<RetainedVersion>,
    /// SHA-256 of everything the package signature covers (manifest, component, assets,
    /// SBOM), recorded at install: assets are only served, and the SBOM only shown, while
    /// the files on disk still match it. Absent in records written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents_sha256: Option<String>,
    /// Set when this version is signed by another publisher key than the version it
    /// replaced (without a valid rotation statement): it inherited nothing and needs
    /// review. Cleared when an administrator enables it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_change: Option<PublisherChange>,
    /// A version waiting for an administrator's approval beside the active one (an
    /// upgrade or activation that needs review, or one signed by another publisher key).
    /// Nothing about the active version changes until it is approved; a rejected
    /// candidate is dropped without a trace in the version history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<StagedCandidate>,
    /// Why the active version needs review or is not running (for example: a dependency
    /// it pins was upgraded past its range). Cleared when an administrator enables it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_reasons: Vec<String>,
    /// The restriction hooks of the active version with its grant (recorded whenever it
    /// starts): what denying stubs answer while the plugin is installed and meant to be
    /// enabled but not running, even when its files cannot be read
    /// ([`crate::hook_policy::HookPolicy::restrictions`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restrictions: Vec<RestrictionHook>,
    /// Whether the active version is security-critical: it has restriction hooks, or its
    /// manifest declares it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub security_critical: bool,
    /// Set while the plugin is *held*: meant to be enabled (it was running) but stopped
    /// until an administrator reviews it, for example because a dependency was upgraded
    /// past its range. Its restriction hooks answer with denying stubs meanwhile; enabling,
    /// disabling or uninstalling it clears this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
    /// What the plugin restricted when it last stopped being in force (an administrator
    /// disabled it): kept, whatever versions are installed or dropped by retention since, until
    /// it runs again. Part of its stub material ([`stub_restrictions`](Self::stub_restrictions)),
    /// so enabling or approving a version that lacks any of it lists it as removed, and
    /// uninstalling it confirms it (seventh review X15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_enforced: Vec<RestrictionHook>,
    /// Changes to the content structure its restriction hooks bind to (a subtype renamed or
    /// deleted, a field deleted) made while the plugin was installed but not running, one line
    /// each ([`crate::PluginManager::note_structure_change`]): its restrictions may no longer
    /// apply as reviewed, so enabling or approving it lists them among what it removes, for an
    /// administrator to acknowledge. Cleared when it runs again (sixth review W7).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structure_notes: Vec<String>,
    /// What kind of package this is: a theme runs no code (see
    /// [`crate::manifest::PackageKind`]). Constant for an id.
    #[serde(
        default,
        skip_serializing_if = "crate::manifest::PackageKind::is_plugin"
    )]
    pub kind: crate::manifest::PackageKind,
}

/// A version staged for review beside the running one ([`PluginRecord::staged`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedCandidate {
    pub version: semver::Version,
    pub verification: Verification,
    pub manifest_sha256: String,
    pub component_sha256: String,
    pub contents_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<CachedArtifact>,
    /// Set when the candidate is signed by another key than the one pinned for the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_change: Option<PublisherChange>,
    /// Why it needs review, one sentence each.
    pub reasons: Vec<String>,
    /// `true` when this is an installed (retained) version an administrator asked to
    /// activate again; its files stay where they are. `false`: a new upload, kept in a
    /// candidate directory of its own until approved.
    #[serde(default)]
    pub retained: bool,
    /// When it was staged (nanoseconds since the Unix epoch; 0 when unknown): the oldest
    /// candidate is evicted first when the site's staging limit is reached.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub staged_at: u64,
    /// The restrictions activating it would remove from the running version (what the
    /// review lists; [`crate::restriction`]). An approval is refused if activating it
    /// would by then remove more than this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removes: Vec<RestrictionHook>,
    /// Activating it would drop the running version's `security_critical` declaration.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drops_security_critical: bool,
    /// Set when the only reason it waits is the site's minimum release age: the Unix
    /// time (seconds) from which [`crate::PluginManager::promote_soaked`] activates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soak_until: Option<u64>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl StagedCandidate {
    /// The digest an administrator's approval must name (see [`consent_digest`]).
    pub fn consent_sha256(&self, id: &Identifier) -> String {
        consent_digest(
            id,
            &self.version,
            &self.contents_sha256,
            self.verification.key(),
        )
    }
}

/// The digest consent is bound to: the plugin id and version, everything the package
/// signature covers (manifest, component, assets, SBOM) and the signing key. Consent given
/// for one digest never enables different code, assets or a different publisher.
pub fn consent_digest(
    id: &Identifier,
    version: &semver::Version,
    contents_sha256: &str,
    signer: Option<&str>,
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"corlith-plugin-consent-v1\0");
    hasher.update(id.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(version.to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(contents_sha256.to_ascii_lowercase().as_bytes());
    hasher.update(b"\0");
    hasher.update(signer.unwrap_or("unsigned").to_ascii_lowercase().as_bytes());
    hex::encode(hasher.finalize())
}

/// The append-only publisher record of one plugin id ([`PluginState::publishers`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherLedger {
    /// Every key ever pinned for the id, oldest first; the last one is the pin.
    pub pins: Vec<PublisherPin>,
    /// What each manifest digest was first installed with, newest last (bounded to
    /// [`PublisherLedger::MAX_MANIFESTS`]; older entries are dropped, which only ever
    /// makes manifest-only consent refuse).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifests: Vec<ManifestBinding>,
}

/// One pinned publisher key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherPin {
    /// Hex public key (`None`: unsigned, only with `allow_unsigned`).
    pub key: Option<String>,
    /// The version that was active when the key was pinned.
    pub version: semver::Version,
    pub reason: PinReason,
}

/// How a key came to be pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinReason {
    /// The first install of the id.
    FirstInstall,
    /// A rotation statement signed by the previously pinned key.
    Rotation,
    /// An administrator approved a version signed by this key.
    Approved,
    /// Recorded from state written before the ledger existed.
    Migrated,
}

/// What a manifest digest was installed with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestBinding {
    pub manifest_sha256: String,
    pub contents_sha256: String,
    pub signer: Option<String>,
    /// The same manifest digest was later installed with other contents or another
    /// signer: the manifest digest alone no longer says what was reviewed.
    #[serde(default)]
    pub ambiguous: bool,
}

impl PublisherLedger {
    /// How many manifest bindings are kept per id.
    pub const MAX_MANIFESTS: usize = 256;

    /// The pinned key: `None` when nothing was ever pinned; `Some(None)` when an unsigned
    /// package was.
    pub fn pinned(&self) -> Option<Option<&str>> {
        self.pins.last().map(|pin| pin.key.as_deref())
    }

    /// Append a pin (nothing is appended when `key` is already the pin).
    pub(crate) fn pin(&mut self, key: Option<&str>, version: &semver::Version, reason: PinReason) {
        let same = match (self.pinned(), key) {
            (Some(Some(pinned)), Some(key)) => pinned.eq_ignore_ascii_case(key),
            (Some(None), None) => true,
            _ => false,
        };
        if !same {
            self.pins.push(PublisherPin {
                key: key.map(str::to_ascii_lowercase),
                version: version.clone(),
                reason,
            });
        }
    }

    /// Remember what `manifest_sha256` was installed with; a second, different
    /// combination makes the manifest digest ambiguous for good. Bindings are
    /// deduplicated by manifest digest and bounded to [`MAX_MANIFESTS`](Self::MAX_MANIFESTS):
    /// when full, the oldest *unambiguous* binding makes room; an `ambiguous` mark is
    /// never evicted, and when every kept binding is ambiguous the new one is not recorded
    /// (so its manifest digest alone is refused). Returns whether anything changed.
    pub(crate) fn bind(
        &mut self,
        manifest_sha256: &str,
        contents_sha256: &str,
        signer: Option<&str>,
    ) -> bool {
        let signer = signer.map(str::to_ascii_lowercase);
        if let Some(existing) = self.manifests.iter_mut().find(|binding| {
            binding
                .manifest_sha256
                .eq_ignore_ascii_case(manifest_sha256)
        }) {
            if !existing.ambiguous
                && (!existing
                    .contents_sha256
                    .eq_ignore_ascii_case(contents_sha256)
                    || existing.signer != signer)
            {
                existing.ambiguous = true;
                return true;
            }
            return false;
        }
        if self.manifests.len() >= Self::MAX_MANIFESTS {
            let Some(oldest) = self.manifests.iter().position(|binding| !binding.ambiguous) else {
                return false;
            };
            self.manifests.remove(oldest);
        }
        self.manifests.push(ManifestBinding {
            manifest_sha256: manifest_sha256.to_ascii_lowercase(),
            contents_sha256: contents_sha256.to_ascii_lowercase(),
            signer,
            ambiguous: false,
        });
        true
    }

    /// Mark `manifest_sha256` ambiguous (replaying a ledger store).
    fn mark_ambiguous(&mut self, manifest_sha256: &str) {
        match self.manifests.iter_mut().find(|binding| {
            binding
                .manifest_sha256
                .eq_ignore_ascii_case(manifest_sha256)
        }) {
            Some(binding) => binding.ambiguous = true,
            None => {
                if self.manifests.len() >= Self::MAX_MANIFESTS
                    && let Some(oldest) = self.manifests.iter().position(|b| !b.ambiguous)
                {
                    self.manifests.remove(oldest);
                }
                if self.manifests.len() < Self::MAX_MANIFESTS {
                    self.manifests.push(ManifestBinding {
                        manifest_sha256: manifest_sha256.to_ascii_lowercase(),
                        contents_sha256: String::new(),
                        signer: None,
                        ambiguous: true,
                    });
                }
            }
        }
    }

    /// Whether a manifest digest alone unambiguously names these contents and signer.
    pub fn manifest_covers(
        &self,
        manifest_sha256: &str,
        contents_sha256: &str,
        signer: Option<&str>,
    ) -> bool {
        self.manifests.iter().any(|binding| {
            binding
                .manifest_sha256
                .eq_ignore_ascii_case(manifest_sha256)
                && !binding.ambiguous
                && binding
                    .contents_sha256
                    .eq_ignore_ascii_case(contents_sha256)
                && binding.signer.as_deref().map(str::to_ascii_lowercase)
                    == signer.map(str::to_ascii_lowercase)
        })
    }
}

/// The publisher key of a plugin changed between two versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherChange {
    /// Hex public key of the version that was replaced (`None`: unsigned).
    pub previous: Option<String>,
    /// Hex public key of this version (`None`: unsigned).
    pub current: Option<String>,
}

/// An installed but inactive version of a plugin, kept so it can be activated again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedVersion {
    pub version: semver::Version,
    /// Status of the plugin when this version stopped being the active one.
    pub status: PluginStatus,
    /// What was granted while this version was the active one.
    pub granted: BTreeSet<Capability>,
    pub verification: Verification,
    pub manifest_sha256: String,
    pub component_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<CachedArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents_sha256: Option<String>,
    /// The restriction hooks this version had while it was the active one (recorded
    /// when it last started): part of the plugin's stub material while the version is
    /// retained (see [`PluginRecord::stub_restrictions`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restrictions: Vec<RestrictionHook>,
}

impl PluginRecord {
    /// Every installed version (retained and active), lowest first.
    pub fn installed_versions(&self) -> Vec<&semver::Version> {
        let mut versions: Vec<&semver::Version> = self
            .retained
            .iter()
            .map(|retained| &retained.version)
            .chain(std::iter::once(&self.version))
            .collect();
        versions.sort();
        versions.dedup();
        versions
    }

    /// The active version, as it would be retained once another version replaces it.
    pub(crate) fn to_retained(&self) -> RetainedVersion {
        RetainedVersion {
            version: self.version.clone(),
            status: self.status,
            granted: self.granted.clone(),
            verification: self.verification.clone(),
            manifest_sha256: self.manifest_sha256.clone(),
            component_sha256: self.component_sha256.clone(),
            artifact: self.artifact.clone(),
            contents_sha256: self.contents_sha256.clone(),
            restrictions: self.restrictions.clone(),
        }
    }

    /// What the plugin's denying stubs answer while it is held: the union of the
    /// restriction sets of the active version and of every retained (recently active)
    /// version, so a held plugin keeps denying what it used to restrict even when its
    /// latest version restricts less (a revoked publisher's last release, say). The
    /// active version's own restrictions come first; what the plugin last enforced
    /// ([`last_enforced`](Self::last_enforced)) is included, whatever retention dropped.
    pub fn stub_restrictions(&self) -> Vec<RestrictionHook> {
        crate::restriction::union(
            std::iter::once(self.restrictions.as_slice())
                .chain(
                    self.retained
                        .iter()
                        .map(|kept| kept.restrictions.as_slice()),
                )
                .chain(std::iter::once(self.last_enforced.as_slice())),
        )
    }

    /// Whether the plugin's restrictions are in force: it is enabled, or held (its stubs
    /// deny in its place).
    pub fn in_force(&self) -> bool {
        self.status == PluginStatus::Enabled || self.hold.is_some()
    }

    /// The publisher key this version is signed with (`None`: unsigned or invalid).
    pub fn publisher(&self) -> Option<&str> {
        self.verification.key()
    }

    /// Every version whose files this record keeps on disk: the installed ones plus a
    /// staged candidate. Nothing in it may be deleted.
    pub fn versions_on_disk(&self) -> Vec<&semver::Version> {
        let mut versions = self.installed_versions();
        if let Some(staged) = &self.staged {
            versions.push(&staged.version);
        }
        versions
    }

    /// The digest an administrator's consent to enable this (active) version must name:
    /// see [`consent_digest`]. A record from before package digests binds the manifest
    /// and component digests instead.
    pub fn consent_sha256(&self) -> String {
        let contents = self
            .contents_sha256
            .clone()
            .unwrap_or_else(|| format!("{}:{}", self.manifest_sha256, self.component_sha256));
        consent_digest(&self.id, &self.version, &contents, self.publisher())
    }
}

/// Everything the manager persists.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginState {
    #[serde(default)]
    pub plugins: BTreeMap<Identifier, PluginRecord>,
    /// The append-only publisher ledger, by plugin id; entries outlive their plugin.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub publishers: BTreeMap<Identifier, PublisherLedger>,
    /// Revoked publisher keys (lowercase hex) with the reason: distinct from "not
    /// trusted", and permanent. Nothing signed by a revoked key installs, starts, is
    /// approved or keeps running; installed plugins signed by one are held with denying
    /// stubs until an administrator disables or uninstalls them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub revoked_keys: BTreeMap<String, String>,
    /// Package contents (lowercase hex digest) an administrator re-authorised to run
    /// despite a revoked or no longer trusted signer
    /// ([`crate::PluginManager::recover_version`]), append-only like the revocations.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub exemptions: BTreeMap<String, Exemption>,
    /// When this site first saw each package contents digest (lowercase hex), by its own
    /// clock: what a minimum release age is measured from, never the publisher's claim.
    /// Append-only like the rest of the ledger: installing the same contents again never
    /// moves it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub first_seen: BTreeMap<String, FirstSeen>,
    /// The soak clock of each package contents digest (lowercase hex) a minimum release
    /// age applied to: when it last became eligible for automatic activation on this site.
    /// A ledger fact ([`LedgerEntry::Soak`]); the last entry wins.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub soak_clocks: BTreeMap<String, SoakClock>,
}

/// The soak clock of one release ([`PluginState::soak_clocks`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoakClock {
    pub id: Identifier,
    /// Unix seconds from which the release has been eligible for automatic activation
    /// without interruption (`None`: it is not; the clock was reset).
    pub since: Option<u64>,
    /// The clock was reset at least once (the release was rejected, refused, superseded or
    /// needed review): only this site's own clock counts for it from then on, never an
    /// earlier time attested for the release.
    #[serde(default)]
    pub reset: bool,
}

impl PluginState {
    /// Start the soak clock of `contents` (a release of `id`) at `now` unless it runs;
    /// returns the clock.
    pub(crate) fn start_soak(&mut self, id: &Identifier, contents: &str, now: u64) -> SoakClock {
        let clock = self
            .soak_clocks
            .entry(contents.to_ascii_lowercase())
            .or_insert_with(|| SoakClock {
                id: id.clone(),
                since: None,
                reset: false,
            });
        if clock.since.is_none() {
            clock.since = Some(now);
        }
        clock.clone()
    }

    /// Reset the soak clock of `contents` (a release of `id`): the release is not eligible
    /// for automatic activation. With `mark`, a release without a clock gets a reset one
    /// (so a later start never counts an attested earlier time). Returns whether anything
    /// changed.
    pub(crate) fn reset_soak(&mut self, id: &Identifier, contents: &str, mark: bool) -> bool {
        let contents = contents.to_ascii_lowercase();
        match self.soak_clocks.get_mut(&contents) {
            Some(clock) if clock.since.is_some() => {
                clock.since = None;
                clock.reset = true;
                true
            }
            Some(_) => false,
            None if mark => {
                self.soak_clocks.insert(
                    contents,
                    SoakClock {
                        id: id.clone(),
                        since: None,
                        reset: true,
                    },
                );
                true
            }
            None => false,
        }
    }
}

/// When this site first saw one package's contents ([`PluginState::first_seen`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstSeen {
    pub id: Identifier,
    /// Unix seconds.
    pub at: u64,
}

/// An administrator's itemised decision to run one exact package despite its signer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exemption {
    pub id: Identifier,
    /// The signer the decision overrides.
    pub key: Option<String>,
    pub reason: String,
}

/// One fact of the append-only publisher ledger, as a separate ledger store keeps it
/// ([`PluginStateStore::ledger`]).
///
/// **One linear chain.** Every entry the manager appends records its position `seq` (0
/// for the first entry) and names its predecessor in `prev`: the [`entry_hash`] of the
/// entry immediately before it (or [`LEDGER_GENESIS`]). The ledger is a single chain: an
/// entry whose `seq` is not its position, or whose `prev` is not the entry right before it
/// (a fork, a removed or inserted row), and any second copy of an entry (the same hash or
/// the same authentication code) is tampering, and is never replayed. [`verify_ledger`]
/// checks it, and its [`LedgerHead`] can be anchored outside the database (cutting the
/// ledger back to before an anchored head is tampering too).
///
/// **Older entries.** Entries written before positions were recorded carry no `seq`;
/// they were chained under the earlier rule (a `prev` naming any earlier entry, so
/// concurrent writers could fork; the very first entries may carry no `prev`), which still
/// applies to them, except that a copy is tampering. They may only come first: the first
/// positioned entry after them must be an [`Upgraded`](Self::Upgraded) (or
/// [`Adopted`](Self::Adopted)) entry recording exactly how many came before and their head
/// digest, and an unpositioned entry after it is tampering.
///
/// **Authentication.** The chain is unkeyed: whoever can insert rows can append a
/// correctly chained entry. With a [`LedgerKey`] configured, every entry the manager
/// appends also carries `mac`, an HMAC-SHA-256 over the chained entry (its `prev` and its
/// `seq` included, so an authentic entry is bound to its position); replay trusts only
/// well-placed entries with a valid `mac`, or entries vouched for by an
/// [`Adopted`](Self::Adopted) checkpoint ([`adopt_ledger_key_decided`]). Anything else is
/// tampering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LedgerEntry {
    /// A key was pinned for a plugin id.
    Pin {
        id: Identifier,
        key: Option<String>,
        version: semver::Version,
        reason: PinReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// A manifest digest was installed with these contents and signer.
    Binding {
        id: Identifier,
        manifest_sha256: String,
        contents_sha256: String,
        signer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// A manifest digest of a plugin id was installed with other contents or signers.
    Ambiguous {
        id: Identifier,
        manifest_sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// A publisher key was revoked.
    Revocation {
        key: String,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// An administrator re-authorised one exact package despite its signer.
    Exemption {
        id: Identifier,
        contents_sha256: String,
        key: Option<String>,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// This site first saw package contents (a release of plugin `id`) at `at` (Unix
    /// seconds, the site's own clock). The first entry for a digest wins. Recorded by
    /// earlier releases; a minimum release age is measured from [`Soak`](Self::Soak) now.
    Seen {
        id: Identifier,
        contents_sha256: String,
        at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// The soak clock of package contents (a release of plugin `id`), by the site's own
    /// clock: `since` is when the release last became eligible for automatic activation on
    /// this site (no review reason outstanding) — what a minimum release age is measured
    /// from ([`crate::ReleaseAgePolicy`]) — and `None` resets the clock (the release was
    /// rejected, refused, superseded or needs review again). The last entry for a digest
    /// wins.
    Soak {
        id: Identifier,
        contents_sha256: String,
        since: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// The one-time switch of a ledger to positioned entries: the `entries` before it
    /// (whose running head digest, [`LedgerHead::digest`], was `digest`) were written under
    /// the earlier chaining rule (see [`LedgerEntry`]).
    Upgraded {
        entries: u64,
        digest: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
    /// The one-time adoption of a [`LedgerKey`] by a ledger written without one
    /// ([`adopt_ledger_key_decided`]): vouches for exactly the `entries` before it, whose
    /// running head digest ([`LedgerHead::digest`]) was `digest`, except those whose
    /// [`entry_hash`] is listed in `rejected` (an administrator decided not to trust them:
    /// never replayed). Like [`Upgraded`](Self::Upgraded), it marks the switch to
    /// positioned entries when the ledger had none.
    Adopted {
        entries: u64,
        digest: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rejected: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev: Option<String>,
        /// The entry's position in the ledger (0 for the first entry): absent in entries
        /// written before positions were recorded (see [`LedgerEntry`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<String>,
    },
}

/// The predecessor named by the first chained entry of an empty ledger.
pub const LEDGER_GENESIS: &str = "corlith-plugin-ledger-genesis";

impl LedgerEntry {
    /// The chaining fields every entry has: `prev`, `seq` and `mac`.
    fn chaining(&self) -> (&Option<String>, &Option<u64>, &Option<String>) {
        match self {
            Self::Pin { prev, seq, mac, .. }
            | Self::Binding { prev, seq, mac, .. }
            | Self::Ambiguous { prev, seq, mac, .. }
            | Self::Revocation { prev, seq, mac, .. }
            | Self::Exemption { prev, seq, mac, .. }
            | Self::Seen { prev, seq, mac, .. }
            | Self::Soak { prev, seq, mac, .. }
            | Self::Upgraded { prev, seq, mac, .. }
            | Self::Adopted { prev, seq, mac, .. } => (prev, seq, mac),
        }
    }

    fn chaining_mut(&mut self) -> (&mut Option<String>, &mut Option<u64>, &mut Option<String>) {
        match self {
            Self::Pin { prev, seq, mac, .. }
            | Self::Binding { prev, seq, mac, .. }
            | Self::Ambiguous { prev, seq, mac, .. }
            | Self::Revocation { prev, seq, mac, .. }
            | Self::Exemption { prev, seq, mac, .. }
            | Self::Seen { prev, seq, mac, .. }
            | Self::Soak { prev, seq, mac, .. }
            | Self::Upgraded { prev, seq, mac, .. }
            | Self::Adopted { prev, seq, mac, .. } => (prev, seq, mac),
        }
    }

    /// The predecessor this entry names (`None`: written before the chain existed).
    pub fn prev(&self) -> Option<&str> {
        self.chaining().0.as_deref()
    }

    /// The entry's position in the ledger (`None`: written before positions were
    /// recorded).
    pub fn seq(&self) -> Option<u64> {
        *self.chaining().1
    }

    /// The entry's authentication code (`None`: written without a [`LedgerKey`]).
    pub fn mac(&self) -> Option<&str> {
        self.chaining().2.as_deref()
    }

    /// Chain the entry onto `to` (the hash of the entry before it) at position `seq`.
    pub(crate) fn place(&mut self, to: String, position: u64) {
        let (prev, seq, _) = self.chaining_mut();
        *prev = Some(to);
        *seq = Some(position);
    }

    /// Authenticate the (already placed) entry with `key`.
    pub(crate) fn seal(&mut self, key: &LedgerKey) {
        *self.chaining_mut().2 = Some(entry_mac(key, self));
    }

    /// Whether the entry carries a valid authentication code under `key`.
    pub fn authentic(&self, key: &LedgerKey) -> bool {
        use hmac::{KeyInit, Mac};
        let Some(Ok(claimed)) = self.mac().map(hex::decode) else {
            return false;
        };
        let Ok(mut mac) = hmac::Hmac::<sha2::Sha256>::new_from_slice(&key.0) else {
            return false;
        };
        mac.update(&mac_input(self));
        mac.verify_slice(&claimed).is_ok()
    }

    /// The plugin id the entry is about (`None`: a revocation, an upgrade or an adoption).
    fn plugin(&self) -> Option<&Identifier> {
        match self {
            Self::Pin { id, .. }
            | Self::Binding { id, .. }
            | Self::Ambiguous { id, .. }
            | Self::Exemption { id, .. }
            | Self::Seen { id, .. }
            | Self::Soak { id, .. } => Some(id),
            Self::Revocation { .. } | Self::Upgraded { .. } | Self::Adopted { .. } => None,
        }
    }

    /// Whether this entry records the switch to positioned entries after exactly `count`
    /// older entries whose running head digest was `digest`.
    fn marks_upgrade(&self, count: usize, head: &str) -> bool {
        match self {
            Self::Upgraded {
                entries, digest, ..
            }
            | Self::Adopted {
                entries, digest, ..
            } => *entries == count as u64 && digest == head,
            _ => false,
        }
    }

    /// One line an administrator can read: what the entry records.
    pub fn describe(&self) -> String {
        let key = |key: &Option<String>| key.clone().unwrap_or_else(|| "unsigned".to_owned());
        match self {
            Self::Pin {
                id,
                key: pinned,
                version,
                reason,
                ..
            } => format!(
                "pins publisher key {} for plugin `{id}` (version {version}, {reason:?})",
                key(pinned)
            ),
            Self::Binding {
                id,
                manifest_sha256,
                contents_sha256,
                signer,
                ..
            } => format!(
                "binds manifest {manifest_sha256} of plugin `{id}` to contents {contents_sha256} \
                 signed by {}",
                key(signer)
            ),
            Self::Ambiguous {
                id,
                manifest_sha256,
                ..
            } => format!("marks manifest {manifest_sha256} of plugin `{id}` ambiguous"),
            Self::Revocation { key, reason, .. } => {
                format!("revokes publisher key {key} ({reason})")
            }
            Self::Exemption {
                id,
                contents_sha256,
                key: signer,
                reason,
                ..
            } => format!(
                "exempts contents {contents_sha256} of plugin `{id}` signed by {} ({reason})",
                key(signer)
            ),
            Self::Seen {
                id,
                contents_sha256,
                at,
                ..
            } => format!("first saw contents {contents_sha256} of plugin `{id}` at {at}"),
            Self::Soak {
                id,
                contents_sha256,
                since,
                ..
            } => match since {
                Some(since) => format!(
                    "starts the soak of contents {contents_sha256} of plugin `{id}` at {since}"
                ),
                None => format!("resets the soak of contents {contents_sha256} of plugin `{id}`"),
            },
            Self::Upgraded { entries, .. } => {
                format!("switches the ledger to positioned entries after {entries} entries")
            }
            Self::Adopted { entries, .. } => format!(
                "an adoption checkpoint vouching for {entries} entries (a key is adopted once, by \
                 this installation's manager: one that is not authentic is forged)"
            ),
        }
    }
}

/// What an entry's authentication code covers: the entry as serialized without its
/// `mac`, its `prev` link (and, for a positioned entry, its `seq`) included. Positioned
/// entries use a domain of their own, so no code computed under the earlier rule verifies
/// as one.
fn mac_input(entry: &LedgerEntry) -> Vec<u8> {
    let mut bare = entry.clone();
    *bare.chaining_mut().2 = None;
    let mut input = match entry.seq() {
        Some(_) => b"corlith-plugin-ledger-mac-v2\0".to_vec(),
        None => b"corlith-plugin-ledger-mac-v1\0".to_vec(),
    };
    input.extend(serde_json::to_vec(&bare).unwrap_or_default());
    input
}

fn entry_mac(key: &LedgerKey, entry: &LedgerEntry) -> String {
    use hmac::{KeyInit, Mac};
    match hmac::Hmac::<sha2::Sha256>::new_from_slice(&key.0) {
        Ok(mut mac) => {
            mac.update(&mac_input(entry));
            hex::encode(mac.finalize().into_bytes())
        }
        // HMAC accepts keys of any length: unreachable, and an empty code never verifies.
        Err(_) => String::new(),
    }
}

/// SHA-256 (hex) of one ledger entry as serialized, its `prev` link included: what the
/// next entry names.
pub fn entry_hash(entry: &LedgerEntry) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"corlith-plugin-ledger-entry-v1\0");
    hasher.update(serde_json::to_vec(entry).unwrap_or_default());
    hex::encode(hasher.finalize())
}

/// What anchors a ledger outside the database: how many entries it had and the running
/// digest over their hashes, in order. Export it with
/// [`crate::PluginManager::ledger_head`] after every lifecycle change and pass it back in
/// [`crate::TrustAnchors::ledger_head`]; the ledger must still start with exactly those
/// entries.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerHead {
    pub entries: u64,
    pub digest: String,
}

/// The secret that authenticates publisher-ledger entries (HMAC-SHA-256): kept outside the
/// database (the kernel reads it from the settings file) and passed to
/// [`crate::PluginManager::open_authenticated`]. With it, only this installation's manager
/// can write a ledger entry that replay trusts; whoever can only write to the database
/// cannot. At least 32 bytes; its `Debug` output never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct LedgerKey(Vec<u8>);

impl LedgerKey {
    /// The shortest secret accepted, in bytes.
    pub const MIN_BYTES: usize = 32;

    /// A key from raw secret bytes (at least [`MIN_BYTES`](Self::MIN_BYTES)).
    pub fn new(secret: impl AsRef<[u8]>) -> Result<Self> {
        let secret = secret.as_ref();
        if secret.len() < Self::MIN_BYTES {
            return Err(Error::invalid(
                "ledger_key",
                msg!("plugin-ledger-key-short", min = Self::MIN_BYTES),
            ));
        }
        Ok(Self(secret.to_vec()))
    }

    /// A key from its hex form (at least 64 hex digits), as a settings file keeps it.
    pub fn from_hex(text: &str) -> Result<Self> {
        let bytes = hex::decode(text.trim())
            .map_err(|_| Error::invalid("ledger_key", msg!("plugin-ledger-key-not-hex")))?;
        Self::new(bytes)
    }
}

impl std::fmt::Debug for LedgerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LedgerKey(..)")
    }
}

fn head_digest(previous: &str, entry: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"corlith-plugin-ledger-head-v1\0");
    hasher.update(previous.as_bytes());
    hasher.update(b"\0");
    hasher.update(entry.as_bytes());
    hex::encode(hasher.finalize())
}

/// The running head digest ([`LedgerHead::digest`]) over all of `entries`.
pub(crate) fn head_of(entries: &[LedgerEntry]) -> String {
    entries.iter().fold(String::new(), |digest, entry| {
        head_digest(&digest, &entry_hash(entry))
    })
}

/// Every entry of `entries` (oldest first) that breaks the single linear chain, with why:
/// a copy of an earlier entry (same hash or same authentication code), a positioned entry
/// not at its position or not naming the entry right before it, the first positioned entry
/// after older ones not recording the upgrade point, an unpositioned entry after it, and,
/// among the older entries, the earlier rule's breaks. None of them is ever replayed.
pub(crate) fn ledger_problems(entries: &[LedgerEntry]) -> Vec<(usize, String)> {
    let mut problems = Vec::new();
    let mut known: BTreeSet<String> = BTreeSet::from([LEDGER_GENESIS.to_owned()]);
    let mut macs: BTreeSet<String> = BTreeSet::new();
    let mut chained = false;
    let mut positioned = false;
    let mut digest = String::new();
    let mut tip = LEDGER_GENESIS.to_owned();
    for (index, entry) in entries.iter().enumerate() {
        let hash = entry_hash(entry);
        let problem = if known.contains(&hash) {
            Some("is a copy of an earlier entry (replayed)".to_owned())
        } else if entry
            .mac()
            .is_some_and(|mac| !macs.insert(mac.to_ascii_lowercase()))
        {
            Some("carries the authentication code of an earlier entry (replayed)".to_owned())
        } else {
            match entry.seq() {
                Some(seq) if seq != index as u64 => Some(format!(
                    "records position {} but is at position {} (moved or copied)",
                    seq + 1,
                    index + 1
                )),
                Some(_) if entry.prev() != Some(tip.as_str()) => Some(
                    "does not name the entry immediately before it (a fork, or an entry was \
                     removed or inserted)"
                        .to_owned(),
                ),
                Some(_) if !positioned && index > 0 && !entry.marks_upgrade(index, &digest) => {
                    Some(
                        "is the first positioned entry but does not record the upgrade point"
                            .to_owned(),
                    )
                }
                Some(_) => {
                    positioned = true;
                    None
                }
                None if positioned => Some(
                    "has no position although it follows the ledger's upgrade to positioned \
                     entries"
                        .to_owned(),
                ),
                None => match entry.prev() {
                    Some(prev) if !known.contains(prev) => Some(
                        "names a predecessor that is not in the ledger before it (an entry was \
                         removed or rewritten)"
                            .to_owned(),
                    ),
                    Some(_) => {
                        chained = true;
                        None
                    }
                    None if chained => {
                        Some("is not chained although earlier entries are".to_owned())
                    }
                    None => None,
                },
            }
        };
        if let Some(problem) = problem {
            problems.push((index, problem));
        }
        digest = head_digest(&digest, &hash);
        known.insert(hash.clone());
        tip = hash;
    }
    problems
}

/// The ids whose publisher was pinned again after the last place `entries` were damaged (the
/// last entry [`ledger_problems`] reports; the end of the ledger when it was only cut back):
/// for every other id the pin replay arrives at may be stale, because the damage may have
/// removed a later pin, a rotation included (eighth review Y12). The removed row could
/// concern any id, so this is a list of exceptions, not of suspects.
pub(crate) fn repinned_after_damage(entries: &[LedgerEntry]) -> BTreeSet<Identifier> {
    let damaged = ledger_problems(entries)
        .into_iter()
        .map(|(index, _)| index)
        .max()
        .unwrap_or(entries.len());
    entries
        .iter()
        .enumerate()
        .filter(|(index, _)| *index > damaged)
        .filter_map(|(_, entry)| match entry {
            LedgerEntry::Pin { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// Verify that `entries` (oldest first) form one linear chain ([`LedgerEntry`]) and, if
/// given, that they still begin with what `anchor` recorded. Returns the head of the whole
/// ledger, or why it was tampered with.
pub fn verify_ledger(
    entries: &[LedgerEntry],
    anchor: Option<&LedgerHead>,
) -> std::result::Result<LedgerHead, String> {
    if let Some((index, problem)) = ledger_problems(entries).into_iter().next() {
        return Err(format!("ledger entry {} {problem}", index + 1));
    }
    let mut digest = String::new();
    let mut anchored = anchor.is_none_or(|anchor| anchor.entries == 0);
    for (index, entry) in entries.iter().enumerate() {
        digest = head_digest(&digest, &entry_hash(entry));
        if let Some(anchor) = anchor
            && anchor.entries == index as u64 + 1
        {
            if anchor.digest != digest {
                return Err(
                    "the ledger no longer begins with the entries its anchored head records"
                        .to_owned(),
                );
            }
            anchored = true;
        }
    }
    if !anchored {
        return Err(format!(
            "the ledger has {} entries, fewer than the {} its anchored head records (it was \
             cut back)",
            entries.len(),
            anchor.map_or(0, |anchor| anchor.entries)
        ));
    }
    Ok(LedgerHead {
        entries: entries.len() as u64,
        digest,
    })
}

/// Which of `entries` (oldest first) replay may trust: never an entry that breaks the
/// linear chain ([`ledger_problems`]: [`verify_ledger`] reports those). Without a key,
/// every other entry. Under `key`: a well-placed entry with a valid authentication code,
/// or one an authentic [`LedgerEntry::Adopted`] checkpoint vouches for (it records exactly
/// the entries before it) and did not reject. Returns the trusted entries and how many
/// others were not (rejected entries are not counted: an administrator decided on them).
pub(crate) fn trusted_entries(
    entries: &[LedgerEntry],
    key: Option<&LedgerKey>,
) -> (Vec<LedgerEntry>, usize) {
    let misplaced: BTreeSet<usize> = ledger_problems(entries)
        .into_iter()
        .map(|(index, _)| index)
        .collect();
    let Some(key) = key else {
        let kept = entries
            .iter()
            .enumerate()
            .filter(|(index, _)| !misplaced.contains(index))
            .map(|(_, entry)| entry.clone())
            .collect();
        return (kept, 0);
    };
    let mut digest = String::new();
    let mut vouched = 0;
    let mut rejected: BTreeSet<String> = BTreeSet::new();
    for (index, entry) in entries.iter().enumerate() {
        if let LedgerEntry::Adopted {
            entries: count,
            digest: recorded,
            rejected: refused,
            ..
        } = entry
            && *count == index as u64
            && *recorded == digest
            && !misplaced.contains(&index)
            && entry.authentic(key)
        {
            vouched = index;
            rejected = refused
                .iter()
                .map(|hash| hash.to_ascii_lowercase())
                .collect();
        }
        digest = head_digest(&digest, &entry_hash(entry));
    }
    let mut untrusted = 0;
    let mut trusted = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if misplaced.contains(&index) {
            continue;
        }
        if index < vouched && rejected.contains(&entry_hash(entry)) {
            continue;
        }
        if index < vouched || entry.authentic(key) {
            trusted.push(entry.clone());
        } else {
            untrusted += 1;
        }
    }
    (trusted, untrusted)
}

/// The record of a key adoption ([`adopt_ledger_key_decided`]), for the kernel's audit
/// log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerAdoption {
    /// The head of the entries the adoption covers (all of them, as they were).
    pub vouched: LedgerHead,
    /// The surplus entries (beyond the anchored head) the administrator accepted, by
    /// [`entry_hash`].
    pub accepted: Vec<String>,
    /// The surplus entries the administrator rejected: never replayed.
    pub rejected: Vec<String>,
}

/// One ledger entry beyond the anchored head ([`ledger_adoption_surplus`]): what an
/// administrator decides on before a key is adopted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SurplusEntry {
    /// Its position in the ledger (0 for the first entry).
    pub position: u64,
    /// Its [`entry_hash`]: what an [`AdoptionDecision`] names.
    pub entry_sha256: String,
    pub entry: LedgerEntry,
    /// What it records, in one line ([`LedgerEntry::describe`]).
    pub summary: String,
}

/// An administrator's decision on every surplus entry of an adoption
/// ([`adopt_ledger_key_decided`]): each one's [`entry_hash`], either accepted (vouched for
/// like the anchored entries) or rejected (never replayed).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AdoptionDecision {
    #[serde(default)]
    pub accept: Vec<String>,
    #[serde(default)]
    pub reject: Vec<String>,
}

/// The entries of the ledger in `store` beyond `anchor` (the head last exported; `None`:
/// none was, so every entry is surplus), decoded for display. Refused (conflict) when the
/// ledger does not verify against the anchor, or the store keeps no separate ledger.
pub async fn ledger_adoption_surplus(
    store: &dyn PluginStateStore,
    anchor: Option<&LedgerHead>,
) -> Result<Vec<SurplusEntry>> {
    let entries = adoptable(store, anchor).await?;
    Ok(surplus_of(&entries, anchor))
}

async fn adoptable(
    store: &dyn PluginStateStore,
    anchor: Option<&LedgerHead>,
) -> Result<Vec<LedgerEntry>> {
    let Some(entries) = store.ledger().await? else {
        return Err(Error::conflict(
            "this plugin state store keeps no separate publisher ledger to authenticate",
        ));
    };
    verify_ledger(&entries, anchor).map_err(|problem| {
        Error::conflict(format!(
            "the publisher ledger does not verify ({problem}); it cannot be adopted"
        ))
    })?;
    Ok(entries)
}

/// How many entries `anchor` vouches for when a key is adopted. It says that they are the ones
/// this site last had, not that they were trusted: once a key was in use, some may have been
/// rejected under it, and a key put in its place cannot tell. Then it vouches for none
/// (release review LK1).
fn vouched_by(entries: &[LedgerEntry], anchor: Option<&LedgerHead>) -> u64 {
    let covered = anchor.map_or(0, |anchor| anchor.entries);
    let known = entries
        .iter()
        .take(usize::try_from(covered).unwrap_or(usize::MAX));
    if known.into_iter().any(|entry| entry.mac().is_some()) {
        0
    } else {
        covered
    }
}

/// Every entry an adoption recorded in `entries` rejected, under whatever key. Nobody but an
/// earlier decision can be meant to trust one, so it stays rejected; a forged record can only
/// deny.
fn rejected_before(entries: &[LedgerEntry]) -> BTreeSet<String> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            LedgerEntry::Adopted { rejected, .. } => Some(rejected),
            _ => None,
        })
        .flatten()
        .map(|hash| hash.to_ascii_lowercase())
        .collect()
}

fn surplus_of(entries: &[LedgerEntry], anchor: Option<&LedgerHead>) -> Vec<SurplusEntry> {
    let covered = vouched_by(entries, anchor);
    entries
        .iter()
        .enumerate()
        .skip(usize::try_from(covered).unwrap_or(usize::MAX))
        .map(|(position, entry)| SurplusEntry {
            position: position as u64,
            entry_sha256: entry_hash(entry),
            entry: entry.clone(),
            summary: entry.describe(),
        })
        .collect()
}

/// [`adopt_ledger_key_decided`] with no decision: adopts only when the ledger is exactly
/// the anchored head (nothing beyond it); otherwise refused (conflict) listing the surplus.
pub async fn adopt_ledger_key(
    store: &dyn PluginStateStore,
    key: &LedgerKey,
    anchor: Option<&LedgerHead>,
) -> Result<LedgerAdoption> {
    adopt_ledger_key_decided(store, key, anchor, &AdoptionDecision::default()).await
}

/// Adopt `key` for a publisher ledger written without one: the explicit, one-time step a
/// site takes when it first configures a [`LedgerKey`] (the manager never does it at
/// open; until it is done, a keyed manager treats every unauthenticated entry as
/// tampering).
///
/// The adoption authenticates exactly what the anchor covers: `anchor` is the head last
/// exported ([`crate::PluginManager::ledger_head`]), kept outside the database. Every entry
/// beyond it (all of them when there is no anchor, or when an entry it covers was written under
/// another key) is *surplus* — possibly appended by
/// whoever can write to the database — and is listed ([`ledger_adoption_surplus`]) for an
/// explicit decision: `decision` must name each surplus entry's hash exactly once, as
/// accepted or rejected, or nothing is adopted (conflict, listing them). Rejected entries
/// stay in the ledger (it is append-only) but are never replayed; what was rejected under an
/// earlier key cannot be accepted.
///
/// Appends one authenticated [`LedgerEntry::Adopted`] checkpoint. Refused (conflict) when
/// the chain does not verify, when the ledger already has an entry authenticated under
/// `key` (adoption is one-time; a forged checkpoint does not count, it is surplus like any
/// other row), or when the store keeps no separate ledger. Anchor the new head afterwards;
/// the kernel writes the returned record to its audit log.
pub async fn adopt_ledger_key_decided(
    store: &dyn PluginStateStore,
    key: &LedgerKey,
    anchor: Option<&LedgerHead>,
    decision: &AdoptionDecision,
) -> Result<LedgerAdoption> {
    let entries = adoptable(store, anchor).await?;
    if already_keyed(&entries, key) {
        return Err(Error::conflict(
            "the publisher ledger is already authenticated; a key is adopted only once",
        ));
    }
    let surplus = surplus_of(&entries, anchor);
    let lower = |hashes: &[String]| -> Vec<String> {
        hashes
            .iter()
            .map(|hash| hash.to_ascii_lowercase())
            .collect()
    };
    let (accept, reject) = (lower(&decision.accept), lower(&decision.reject));
    let mut named: Vec<&String> = accept.iter().chain(&reject).collect();
    named.sort();
    let mut listed: Vec<&String> = surplus.iter().map(|entry| &entry.entry_sha256).collect();
    listed.sort();
    if named != listed {
        let items: Vec<String> = surplus
            .iter()
            .map(|entry| {
                format!(
                    "entry {} ({}): {}",
                    entry.position + 1,
                    entry.entry_sha256,
                    entry.summary
                )
            })
            .collect();
        return Err(Error::conflict(format!(
            "the publisher ledger has {} entries beyond the anchored head, which only an \
             administrator's decision can vouch for; adopt with a decision accepting or \
             rejecting each of them exactly once: {}",
            surplus.len(),
            items.join("; ")
        )));
    }
    let before = rejected_before(&entries);
    if let Some(hash) = accept.iter().find(|hash| before.contains(*hash)) {
        return Err(Error::conflict(format!(
            "entry {hash} was rejected when an earlier key was adopted; it stays rejected"
        )));
    }
    let head = LedgerHead {
        entries: entries.len() as u64,
        digest: head_of(&entries),
    };
    let rejected: Vec<String> = entries
        .iter()
        .map(entry_hash)
        .filter(|hash| reject.contains(hash) || before.contains(hash))
        .collect();
    let accepted: Vec<String> = surplus
        .iter()
        .map(|entry| entry.entry_sha256.clone())
        .filter(|hash| accept.contains(hash))
        .collect();
    let mut adopted = LedgerEntry::Adopted {
        entries: head.entries,
        digest: head.digest.clone(),
        rejected: rejected.clone(),
        prev: None,
        seq: None,
        mac: None,
    };
    adopted.place(ledger_tip(&entries), head.entries);
    adopted.seal(key);
    store.append_ledger(&[adopted]).await?;
    tracing::warn!(entries = head.entries, digest = %head.digest, accepted = accepted.len(), rejected = rejected.len(), "publisher ledger key adopted");
    Ok(LedgerAdoption {
        vouched: head,
        accepted,
        rejected,
    })
}

/// Whether `entries` were already written under `key`: an entry it authenticates (an
/// adoption checkpoint counts only when it is authentic).
fn already_keyed(entries: &[LedgerEntry], key: &LedgerKey) -> bool {
    entries.iter().any(|entry| entry.authentic(key))
}

/// Whether `entries`, opened with `key` and `anchor`, wait for the key to be adopted and can
/// be: there are entries, none authenticated under `key`, and they verify against `anchor` (what
/// [`adopt_ledger_key_decided`] requires). A manager opened on such a ledger appends nothing
/// (seventh review X13).
pub(crate) fn adoption_possible(
    entries: &[LedgerEntry],
    key: &LedgerKey,
    anchor: Option<&LedgerHead>,
) -> bool {
    !entries.is_empty() && !already_keyed(entries, key) && verify_ledger(entries, anchor).is_ok()
}

/// Whether the ledger in `store` must be adopted ([`adopt_ledger_key_decided`]) before a
/// manager opened with `key` trusts it: it has entries and none authenticated under `key`
/// (a forged adoption checkpoint does not count). The kernel checks this at startup when a
/// key is configured, lists the surplus ([`ledger_adoption_surplus`]), adopts on an
/// administrator's decision (auditing it), then opens the manager.
pub async fn ledger_adoption_needed(store: &dyn PluginStateStore, key: &LedgerKey) -> Result<bool> {
    Ok(match store.ledger().await? {
        Some(entries) => !entries.is_empty() && !already_keyed(&entries, key),
        None => false,
    })
}

/// The hash the next appended entry names: the last entry's, or [`LEDGER_GENESIS`].
pub(crate) fn ledger_tip(entries: &[LedgerEntry]) -> String {
    entries
        .last()
        .map_or_else(|| LEDGER_GENESIS.to_owned(), entry_hash)
}

/// Whether the next entry appended to `entries` must be preceded by an
/// [`LedgerEntry::Upgraded`] marker: the ledger has entries and none is positioned yet.
pub(crate) fn needs_upgrade(entries: &[LedgerEntry]) -> bool {
    !entries.is_empty() && entries.iter().all(|entry| entry.seq().is_none())
}

impl PluginState {
    /// The ledger facts `self` has that `before` does not (what a ledger store must
    /// append when `self` replaces `before`).
    pub(crate) fn ledger_since(&self, before: &PluginState) -> Vec<LedgerEntry> {
        let mut entries = Vec::new();
        let empty = PublisherLedger::default();
        for (id, ledger) in &self.publishers {
            let old = before.publishers.get(id).unwrap_or(&empty);
            for pin in ledger.pins.iter().filter(|pin| !old.pins.contains(pin)) {
                entries.push(LedgerEntry::Pin {
                    id: id.clone(),
                    key: pin.key.clone(),
                    version: pin.version.clone(),
                    reason: pin.reason,
                    prev: None,
                    seq: None,
                    mac: None,
                });
            }
            for binding in &ledger.manifests {
                let known = old
                    .manifests
                    .iter()
                    .find(|known| known.manifest_sha256 == binding.manifest_sha256);
                if known.is_none_or(|known| {
                    known.contents_sha256 != binding.contents_sha256
                        || known.signer != binding.signer
                }) && !binding.contents_sha256.is_empty()
                {
                    entries.push(LedgerEntry::Binding {
                        id: id.clone(),
                        manifest_sha256: binding.manifest_sha256.clone(),
                        contents_sha256: binding.contents_sha256.clone(),
                        signer: binding.signer.clone(),
                        prev: None,
                        seq: None,
                        mac: None,
                    });
                }
                if binding.ambiguous && !known.is_some_and(|known| known.ambiguous) {
                    entries.push(LedgerEntry::Ambiguous {
                        id: id.clone(),
                        manifest_sha256: binding.manifest_sha256.clone(),
                        prev: None,
                        seq: None,
                        mac: None,
                    });
                }
            }
        }
        for (key, reason) in &self.revoked_keys {
            if !before.revoked_keys.contains_key(key) {
                entries.push(LedgerEntry::Revocation {
                    key: key.clone(),
                    reason: reason.clone(),
                    prev: None,
                    seq: None,
                    mac: None,
                });
            }
        }
        for (contents, exemption) in &self.exemptions {
            if !before.exemptions.contains_key(contents) {
                entries.push(LedgerEntry::Exemption {
                    id: exemption.id.clone(),
                    contents_sha256: contents.clone(),
                    key: exemption.key.clone(),
                    reason: exemption.reason.clone(),
                    prev: None,
                    seq: None,
                    mac: None,
                });
            }
        }
        for (contents, seen) in &self.first_seen {
            if !before.first_seen.contains_key(contents) {
                entries.push(LedgerEntry::Seen {
                    id: seen.id.clone(),
                    contents_sha256: contents.clone(),
                    at: seen.at,
                    prev: None,
                    seq: None,
                    mac: None,
                });
            }
        }
        for (contents, clock) in &self.soak_clocks {
            if before
                .soak_clocks
                .get(contents)
                .is_none_or(|known| known.since != clock.since || known.reset != clock.reset)
            {
                entries.push(LedgerEntry::Soak {
                    id: clock.id.clone(),
                    contents_sha256: contents.clone(),
                    since: clock.since,
                    prev: None,
                    seq: None,
                    mac: None,
                });
            }
        }
        entries
    }

    /// The plugin ids whose publisher facts (pins, bindings, exemptions) the state row
    /// has beyond `ledger` (the state replayed from the ledger): once a ledger exists that
    /// is tampering, never something to import.
    pub(crate) fn unledgered_ids(&self, ledger: &PluginState) -> BTreeSet<Identifier> {
        self.ledger_since(ledger)
            .into_iter()
            .filter_map(|entry| entry.plugin().cloned())
            .collect()
    }

    /// Replace the ledger part of `self` (pins, bindings, revocations) with what
    /// `entries` record, replayed in order.
    pub(crate) fn adopt_ledger(&mut self, entries: &[LedgerEntry]) {
        self.publishers.clear();
        self.revoked_keys.clear();
        self.exemptions.clear();
        self.first_seen.clear();
        self.soak_clocks.clear();
        for entry in entries {
            match entry {
                LedgerEntry::Pin {
                    id,
                    key,
                    version,
                    reason,
                    ..
                } => {
                    let ledger = self.publishers.entry(id.clone()).or_default();
                    let pin = PublisherPin {
                        key: key.as_deref().map(str::to_ascii_lowercase),
                        version: version.clone(),
                        reason: *reason,
                    };
                    if ledger.pins.last() != Some(&pin) {
                        ledger.pins.push(pin);
                    }
                }
                LedgerEntry::Binding {
                    id,
                    manifest_sha256,
                    contents_sha256,
                    signer,
                    ..
                } => {
                    self.publishers.entry(id.clone()).or_default().bind(
                        manifest_sha256,
                        contents_sha256,
                        signer.as_deref(),
                    );
                }
                LedgerEntry::Ambiguous {
                    id,
                    manifest_sha256,
                    ..
                } => self
                    .publishers
                    .entry(id.clone())
                    .or_default()
                    .mark_ambiguous(manifest_sha256),
                LedgerEntry::Revocation { key, reason, .. } => {
                    self.revoked_keys
                        .entry(key.to_ascii_lowercase())
                        .or_insert_with(|| reason.clone());
                }
                LedgerEntry::Exemption {
                    id,
                    contents_sha256,
                    key,
                    reason,
                    ..
                } => {
                    self.exemptions
                        .entry(contents_sha256.to_ascii_lowercase())
                        .or_insert_with(|| Exemption {
                            id: id.clone(),
                            key: key.as_deref().map(str::to_ascii_lowercase),
                            reason: reason.clone(),
                        });
                }
                LedgerEntry::Seen {
                    id,
                    contents_sha256,
                    at,
                    ..
                } => {
                    self.first_seen
                        .entry(contents_sha256.to_ascii_lowercase())
                        .or_insert_with(|| FirstSeen {
                            id: id.clone(),
                            at: *at,
                        });
                }
                LedgerEntry::Soak {
                    id,
                    contents_sha256,
                    since,
                    ..
                } => {
                    let clock = self
                        .soak_clocks
                        .entry(contents_sha256.to_ascii_lowercase())
                        .or_insert_with(|| SoakClock {
                            id: id.clone(),
                            since: None,
                            reset: false,
                        });
                    clock.since = *since;
                    clock.reset |= since.is_none();
                }
                LedgerEntry::Upgraded { .. } | LedgerEntry::Adopted { .. } => {}
            }
        }
    }

    /// Whether `key` (hex) is revoked.
    pub fn is_revoked(&self, key: Option<&str>) -> bool {
        key.is_some_and(|key| self.revoked_keys.contains_key(&key.to_ascii_lowercase()))
    }
    /// Seed the ledger from records written before it existed: the pin is the key of the
    /// version that was in use (or, while a publisher change awaits review, the key that
    /// was pinned before it). Returns whether anything was added.
    pub(crate) fn migrate_ledger(&mut self) -> bool {
        let mut changed = false;
        for record in self.plugins.values() {
            let ledger = self.publishers.entry(record.id.clone()).or_default();
            if ledger.pinned().is_none() {
                let key = match &record.publisher_change {
                    Some(change) => change.previous.as_deref(),
                    None => record.publisher(),
                };
                ledger.pin(key, &record.version, PinReason::Migrated);
                // What each installed manifest digest was installed with (as known now).
                if let Some(contents) = &record.contents_sha256 {
                    ledger.bind(&record.manifest_sha256, contents, record.publisher());
                }
                for retained in &record.retained {
                    if let Some(contents) = &retained.contents_sha256 {
                        ledger.bind(
                            &retained.manifest_sha256,
                            contents,
                            retained.verification.key(),
                        );
                    }
                }
                changed = true;
            }
        }
        changed
    }
}

/// Storage for [`PluginState`].
///
/// **Invariant** (for stores shared by several server instances): a save from an instance
/// that has not observed revision N can never overwrite revision N. A store that enforces
/// it with a compare-and-swap cursor advances that cursor only in [`load`](Self::load)
/// (which the manager calls only when it adopts the state it reads) and in a successful
/// [`save`](Self::save); [`peek`](Self::peek) never moves it.
#[async_trait]
pub trait PluginStateStore: Send + Sync {
    /// The saved state, or the default when nothing was saved yet. The caller adopts what
    /// it reads: a compare-and-swap store records the revision read as the one the next
    /// save must replace.
    async fn load(&self) -> Result<PluginState>;
    /// Replace the saved state atomically.
    async fn save(&self, state: &PluginState) -> Result<()>;
    /// The saved state as it is now, **without** adopting it: a compare-and-swap store
    /// must not change the revision its next save expects. The manager uses this for
    /// every read that only informs a decision (may these files be deleted?), never for
    /// state it goes on to save.
    ///
    /// The default refuses (`Error::Internal`), and every caller treats a refused peek as
    /// "the state cannot be read": files are then kept, never deleted. Implementations
    /// should override it with a plain read.
    async fn peek(&self) -> Result<PluginState> {
        Err(Error::internal(
            "this plugin state store cannot be read without adopting the state (no `peek`)",
        ))
    }

    /// Every fact of the publisher ledger, oldest first, from a store kept **apart from
    /// the state** — or `None` when this store has none, in which case the ledger lives in
    /// the state ([`PluginState::publishers`], [`PluginState::revoked_keys`]) and is
    /// append-only only by the manager's convention (deleting the state resets it).
    ///
    /// **Contract** for a store that returns `Some` (the kernel's table-backed store
    /// should): the ledger is a separate table (or file) from the state; rows are only
    /// ever inserted by [`append_ledger`](Self::append_ledger), never updated or deleted by
    /// any code path (no uninstall, reset, import or migration removes one); reading it
    /// never adopts anything. The manager replays it at open (it wins over the state's
    /// copy). If it is empty while plugin files exist on disk, the manager treats that as
    /// tampering: every installed or newly installed plugin found on disk needs review.
    async fn ledger(&self) -> Result<Option<Vec<LedgerEntry>>> {
        Ok(None)
    }

    /// Append `entries` to the separate ledger store (called before the state that
    /// records them is saved, so a failed save can only leave an extra pin, never a
    /// missing one). Only called when [`ledger`](Self::ledger) returned `Some`; the default
    /// refuses.
    ///
    /// The manager places `entries` right after the ledger as it read it just before (each
    /// records its position and names the entry before it): the ledger is one linear chain
    /// ([`LedgerEntry`]). A store shared by several instances must therefore serialize
    /// appends with that read (the kernel appends under its authority gate's lock), or
    /// refuse an append whose first entry does not name the current last entry; otherwise
    /// two writers fork the chain, which every reader then reports as tampering.
    async fn append_ledger(&self, entries: &[LedgerEntry]) -> Result<()> {
        let _ = entries;
        Err(Error::internal(
            "this plugin state store has no separate publisher ledger",
        ))
    }
}

/// [`PluginStateStore`] backed by one JSON file, replaced atomically on every save.
#[derive(Debug, Clone)]
pub struct JsonFileStateStore {
    path: PathBuf,
}

impl JsonFileStateStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Where the append-only publisher ledger is kept: beside the state, never in it.
    pub fn ledger_path(&self) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".ledger");
        self.path.with_file_name(name)
    }
}

impl JsonFileStateStore {
    async fn read(&self) -> Result<PluginState> {
        match tokio::fs::read(&self.path).await {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                Error::storage(format!(
                    "plugin state {} is corrupt: {error}",
                    self.path.display()
                ))
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(PluginState::default())
            }
            Err(error) => Err(Error::storage(format!(
                "could not read plugin state {}: {error}",
                self.path.display()
            ))),
        }
    }
}

#[async_trait]
impl PluginStateStore for JsonFileStateStore {
    /// The file has no revision: loading and peeking are the same plain read.
    async fn load(&self) -> Result<PluginState> {
        self.read().await
    }

    async fn peek(&self) -> Result<PluginState> {
        self.read().await
    }

    /// The ledger is a separate JSON-lines file beside the state (`<state>.ledger`),
    /// opened only for appending.
    async fn ledger(&self) -> Result<Option<Vec<LedgerEntry>>> {
        let path = self.ledger_path();
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(Error::storage(format!(
                    "could not read the publisher ledger {}: {error}",
                    path.display()
                )));
            }
        };
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str(line).map_err(|error| {
                    Error::storage(format!(
                        "the publisher ledger {} is corrupt: {error}",
                        path.display()
                    ))
                })
            })
            .collect::<Result<Vec<_>>>()
            .map(Some)
    }

    async fn append_ledger(&self, entries: &[LedgerEntry]) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let mut lines = String::new();
        for entry in entries {
            lines.push_str(&serde_json::to_string(entry).map_err(Error::internal)?);
            lines.push('\n');
        }
        let path = self.ledger_path();
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(Error::storage)?;
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .await
            .map_err(Error::storage)?;
        file.write_all(lines.as_bytes())
            .await
            .map_err(Error::storage)?;
        file.sync_all().await.map_err(Error::storage)
    }

    async fn save(&self, state: &PluginState) -> Result<()> {
        let json = serde_json::to_vec_pretty(state).map_err(Error::internal)?;
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(Error::storage)?;
        }
        let suffix: u64 = rand::random();
        let temporary = self.path.with_extension(format!("tmp-{suffix:016x}"));
        tokio::fs::write(&temporary, json)
            .await
            .map_err(Error::storage)?;
        if let Err(error) = tokio::fs::rename(&temporary, &self.path).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(Error::storage(format!(
                "could not save plugin state {}: {error}",
                self.path.display()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn json_file_store_round_trips_and_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = JsonFileStateStore::new(dir.path().join("nested/plugins.json"));
        assert_eq!(store.load().await.expect("loads"), PluginState::default());

        let id = Identifier::new("hello").expect("valid");
        let mut state = PluginState::default();
        state.plugins.insert(
            id.clone(),
            PluginRecord {
                id,
                version: semver::Version::new(1, 0, 0),
                status: PluginStatus::NeedsReview,
                granted: ["kv".parse().expect("valid")].into_iter().collect(),
                verification: Verification::Unsigned,
                manifest_sha256: "aa".into(),
                component_sha256: "bb".into(),
                artifact: None,
                previous: Some(semver::Version::new(0, 9, 0)),
                retained: vec![RetainedVersion {
                    version: semver::Version::new(0, 9, 0),
                    status: PluginStatus::Enabled,
                    granted: BTreeSet::new(),
                    verification: Verification::Unsigned,
                    manifest_sha256: "cc".into(),
                    component_sha256: "dd".into(),
                    artifact: Some(CachedArtifact {
                        key: "modules/x/y".into(),
                        sha256: "ee".into(),
                        component_sha256: "dd".into(),
                    }),
                    contents_sha256: None,
                    restrictions: Vec::new(),
                }],
                contents_sha256: Some("ff".into()),
                publisher_change: Some(PublisherChange {
                    previous: Some("01".into()),
                    current: None,
                }),
                staged: None,
                review_reasons: Vec::new(),
                restrictions: Vec::new(),
                security_critical: false,
                hold: None,
                last_enforced: Vec::new(),
                structure_notes: Vec::new(),
                kind: Default::default(),
            },
        );
        store.save(&state).await.expect("saves");
        store.save(&state).await.expect("overwrites");
        assert_eq!(store.load().await.expect("loads"), state);
        let record = &state.plugins[&Identifier::new("hello").expect("valid")];
        assert_eq!(
            record.installed_versions(),
            [
                &semver::Version::new(0, 9, 0),
                &semver::Version::new(1, 0, 0)
            ]
        );

        // State written before versions were retained still loads.
        let legacy = br#"{"plugins":{"x":{"id":"x","version":"1.0.0","status":"enabled",
            "granted":["log"],"verification":{"kind":"unsigned"},
            "manifest_sha256":"a","component_sha256":"b"}}}"#;
        tokio::fs::write(dir.path().join("nested/plugins.json"), legacy)
            .await
            .expect("write");
        let loaded = store.load().await.expect("legacy loads");
        let record = &loaded.plugins[&Identifier::new("x").expect("valid")];
        assert!(record.retained.is_empty() && record.previous.is_none());
        assert!(record.artifact.is_none());

        tokio::fs::write(dir.path().join("nested/plugins.json"), b"{")
            .await
            .expect("write");
        assert!(matches!(store.load().await, Err(Error::Storage(_))));
    }

    /// A store written before `peek` existed.
    struct LoadOnly;

    #[async_trait]
    impl PluginStateStore for LoadOnly {
        async fn load(&self) -> Result<PluginState> {
            Ok(PluginState::default())
        }
        async fn save(&self, _: &PluginState) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn peek_reads_without_adopting_and_defaults_to_refusing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = JsonFileStateStore::new(dir.path().join("p.json"));
        assert_eq!(store.peek().await.expect("peeks"), PluginState::default());
        assert!(matches!(LoadOnly.peek().await, Err(Error::Internal(_))));
        assert!(
            LoadOnly.load().await.is_ok() && LoadOnly.save(&PluginState::default()).await.is_ok()
        );
    }

    fn version(text: &str) -> semver::Version {
        semver::Version::parse(text).expect("version")
    }

    #[test]
    fn the_ledger_only_appends_and_tracks_manifest_ambiguity() {
        let mut ledger = PublisherLedger::default();
        assert_eq!(ledger.pinned(), None);
        ledger.pin(Some("AA"), &version("1.0.0"), PinReason::FirstInstall);
        ledger.pin(Some("aa"), &version("1.1.0"), PinReason::Rotation);
        assert_eq!(ledger.pins.len(), 1, "the same key is not pinned twice");
        ledger.pin(Some("bb"), &version("2.0.0"), PinReason::Approved);
        ledger.pin(None, &version("3.0.0"), PinReason::Approved);
        ledger.pin(None, &version("3.0.1"), PinReason::Approved);
        assert_eq!(ledger.pinned(), Some(None));
        assert_eq!(ledger.pins.len(), 3);
        assert_eq!(ledger.pins[0].key.as_deref(), Some("aa"));

        ledger.bind("M1", "c1", Some("aa"));
        assert!(ledger.manifest_covers("m1", "C1", Some("AA")));
        assert!(!ledger.manifest_covers("m1", "c2", Some("aa")));
        assert!(!ledger.manifest_covers("m1", "c1", None));
        ledger.bind("m1", "c1", Some("aa"));
        assert!(
            ledger.manifest_covers("m1", "c1", Some("aa")),
            "the same package again"
        );
        ledger.bind("m1", "c1", Some("bb"));
        assert!(
            !ledger.manifest_covers("m1", "c1", Some("aa")),
            "ambiguous for good"
        );
        for n in 0..PublisherLedger::MAX_MANIFESTS + 5 {
            ledger.bind(&format!("x{n}"), "c", None);
        }
        assert_eq!(ledger.manifests.len(), PublisherLedger::MAX_MANIFESTS);
        assert!(
            !ledger.manifest_covers("x0", "c", None),
            "dropped entries refuse"
        );
    }

    #[test]
    fn old_state_gains_a_ledger_and_consent_digests_differ_by_signer() {
        let record = |id: &str, key: &str, change: Option<PublisherChange>| PluginRecord {
            id: Identifier::new(id).expect("valid"),
            version: version("1.0.0"),
            status: PluginStatus::Enabled,
            granted: BTreeSet::new(),
            verification: Verification::Trusted { key: key.into() },
            manifest_sha256: "m".into(),
            component_sha256: "c".into(),
            artifact: None,
            previous: None,
            retained: vec![RetainedVersion {
                version: version("0.9.0"),
                status: PluginStatus::Enabled,
                granted: BTreeSet::new(),
                verification: Verification::Trusted { key: key.into() },
                manifest_sha256: "m0".into(),
                component_sha256: "c0".into(),
                artifact: None,
                contents_sha256: Some("p0".into()),
                restrictions: Vec::new(),
            }],
            contents_sha256: Some("p".into()),
            publisher_change: change,
            staged: None,
            review_reasons: Vec::new(),
            restrictions: Vec::new(),
            security_critical: true,
            hold: Some("held".into()),
            last_enforced: Vec::new(),
            structure_notes: Vec::new(),
            kind: Default::default(),
        };
        let mut state = PluginState::default();
        for record in [
            record("plain", "aa", None),
            record(
                "pending",
                "bb",
                Some(PublisherChange {
                    previous: Some("aa".into()),
                    current: Some("bb".into()),
                }),
            ),
        ] {
            state.plugins.insert(record.id.clone(), record);
        }
        assert!(state.migrate_ledger());
        assert!(!state.migrate_ledger(), "only once");
        let ledger = |id: &str| &state.publishers[&Identifier::new(id).expect("valid")];
        assert_eq!(ledger("plain").pinned(), Some(Some("aa")));
        assert_eq!(
            ledger("pending").pinned(),
            Some(Some("aa")),
            "the key pinned before"
        );
        assert!(ledger("plain").manifest_covers("m", "p", Some("aa")));
        assert!(ledger("plain").manifest_covers("m0", "p0", Some("aa")));
        assert_eq!(ledger("plain").pins[0].reason, PinReason::Migrated);

        let plain = &state.plugins[&Identifier::new("plain").expect("valid")];
        let mut resigned = plain.clone();
        resigned.verification = Verification::Trusted { key: "cc".into() };
        assert_ne!(plain.consent_sha256(), resigned.consent_sha256());
        let mut legacy = plain.clone();
        legacy.contents_sha256 = None;
        assert_ne!(plain.consent_sha256(), legacy.consent_sha256());
        let staged = StagedCandidate {
            version: version("1.0.0"),
            verification: plain.verification.clone(),
            manifest_sha256: "m".into(),
            component_sha256: "c".into(),
            contents_sha256: "p".into(),
            artifact: None,
            publisher_change: None,
            reasons: Vec::new(),
            retained: false,
            staged_at: 0,
            removes: Vec::new(),
            drops_security_critical: false,
            soak_until: None,
        };
        assert_eq!(staged.consent_sha256(&plain.id), plain.consent_sha256());
        let mut with_candidate = plain.clone();
        with_candidate.staged = Some(StagedCandidate {
            version: version("2.0.0"),
            ..staged
        });
        assert_eq!(with_candidate.versions_on_disk().len(), 3);
        assert_eq!(with_candidate.installed_versions().len(), 2);
        // The new fields round-trip and old state (without them) still loads.
        let json = serde_json::to_string(&state).expect("json");
        assert_eq!(
            serde_json::from_str::<PluginState>(&json).expect("loads"),
            state
        );
    }

    fn key(byte: u8) -> LedgerKey {
        LedgerKey::new([byte; 32]).expect("key")
    }

    fn pin(id: &str, signer: &str) -> LedgerEntry {
        LedgerEntry::Pin {
            id: Identifier::new(id).expect("id"),
            key: Some(signer.to_owned()),
            version: version("1.0.0"),
            reason: PinReason::FirstInstall,
            prev: None,
            seq: None,
            mac: None,
        }
    }

    /// Chain (and, with `key`, authenticate) `entries` as the manager appends them.
    fn chained(entries: Vec<LedgerEntry>, key: Option<&LedgerKey>) -> Vec<LedgerEntry> {
        let mut tip = LEDGER_GENESIS.to_owned();
        entries
            .into_iter()
            .enumerate()
            .map(|(index, mut entry)| {
                entry.place(tip.clone(), index as u64);
                if let Some(key) = key {
                    entry.seal(key);
                }
                tip = entry_hash(&entry);
                entry
            })
            .collect()
    }

    /// Chain `entries` as releases before positions were recorded did (no `seq`; with
    /// `key`, the earlier authentication code).
    fn legacy(entries: Vec<LedgerEntry>, key: Option<&LedgerKey>) -> Vec<LedgerEntry> {
        let mut tip = LEDGER_GENESIS.to_owned();
        entries
            .into_iter()
            .map(|mut entry| {
                *entry.chaining_mut().0 = Some(tip.clone());
                if let Some(key) = key {
                    entry.seal(key);
                }
                tip = entry_hash(&entry);
                entry
            })
            .collect()
    }

    /// `entry` placed after `ledger` (and sealed with `key`).
    fn appended(
        ledger: &[LedgerEntry],
        mut entry: LedgerEntry,
        key: Option<&LedgerKey>,
    ) -> LedgerEntry {
        entry.place(ledger_tip(ledger), ledger.len() as u64);
        if let Some(key) = key {
            entry.seal(key);
        }
        entry
    }

    fn adopted(ledger: &[LedgerEntry], rejected: Vec<String>) -> LedgerEntry {
        LedgerEntry::Adopted {
            entries: ledger.len() as u64,
            digest: head_of(ledger),
            rejected,
            prev: None,
            seq: None,
            mac: None,
        }
    }

    #[test]
    fn only_authenticated_or_adopted_entries_are_trusted() {
        let every = chained(
            vec![
                pin("a", "aa"),
                LedgerEntry::Binding {
                    id: Identifier::new("a").expect("id"),
                    manifest_sha256: "m".into(),
                    contents_sha256: "c".into(),
                    signer: None,
                    prev: None,
                    seq: None,
                    mac: None,
                },
                LedgerEntry::Ambiguous {
                    id: Identifier::new("a").expect("id"),
                    manifest_sha256: "m".into(),
                    prev: None,
                    seq: None,
                    mac: None,
                },
                LedgerEntry::Revocation {
                    key: "k".into(),
                    reason: "r".into(),
                    prev: None,
                    seq: None,
                    mac: None,
                },
                LedgerEntry::Exemption {
                    id: Identifier::new("a").expect("id"),
                    contents_sha256: "c".into(),
                    key: None,
                    reason: "r".into(),
                    prev: None,
                    seq: None,
                    mac: None,
                },
                LedgerEntry::Seen {
                    id: Identifier::new("a").expect("id"),
                    contents_sha256: "c".into(),
                    at: 1,
                    prev: None,
                    seq: None,
                    mac: None,
                },
                LedgerEntry::Soak {
                    id: Identifier::new("a").expect("id"),
                    contents_sha256: "c".into(),
                    since: Some(1),
                    prev: None,
                    seq: None,
                    mac: None,
                },
            ],
            Some(&key(3)),
        );
        assert!(every.iter().all(|entry| entry.authentic(&key(3))
            && entry.prev().is_some()
            && entry.seq().is_some()));
        assert_eq!(trusted_entries(&every, Some(&key(3))).1, 0);
        let sealed = chained(vec![pin("a", "aa"), pin("b", "bb")], Some(&key(1)));
        assert_eq!(trusted_entries(&sealed, Some(&key(1))), (sealed.clone(), 0));
        assert_eq!(trusted_entries(&sealed, Some(&key(2))).1, 2, "another key");
        // An adoption checkpoint vouches for exactly the entries before it.
        let mut ledger = chained(vec![pin("a", "aa"), pin("b", "bb")], None);
        let checkpoint = appended(&ledger, adopted(&ledger, Vec::new()), Some(&key(1)));
        ledger.push(checkpoint.clone());
        let forged = appended(&ledger, pin("c", "cc"), None);
        ledger.push(forged);
        let (trusted, untrusted) = trusted_entries(&ledger, Some(&key(1)));
        assert_eq!((trusted.len(), untrusted), (3, 1));
        // A checkpoint with the wrong count or digest, or forged, vouches for nothing.
        let head = verify_ledger(&ledger[..2], None).expect("verifies");
        for broken in [
            LedgerEntry::Adopted {
                entries: 1,
                digest: head.digest.clone(),
                rejected: Vec::new(),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Adopted {
                entries: 2,
                digest: "0".repeat(64),
                rejected: Vec::new(),
                prev: None,
                seq: None,
                mac: None,
            },
        ] {
            let mut ledger = ledger[..2].to_vec();
            ledger.push(appended(&ledger, broken, Some(&key(1))));
            assert_eq!(trusted_entries(&ledger, Some(&key(1))).1, 2);
        }
        let mut unsealed = checkpoint;
        *unsealed.chaining_mut().2 = Some("zz".into());
        let ledger = [ledger[0].clone(), ledger[1].clone(), unsealed];
        assert_eq!(trusted_entries(&ledger, Some(&key(1))).1, 3);
    }

    #[test]
    fn the_ledger_is_one_linear_chain_of_entries_bound_to_their_place() {
        let id = Identifier::new("a").expect("id");
        let sealed = chained(
            vec![pin("a", "k1"), pin("a", "k2"), pin("b", "bb")],
            Some(&key(1)),
        );
        assert!(verify_ledger(&sealed, None).is_ok());
        // A byte-identical copy of an authentic entry, anywhere later: tampering, and
        // never replayed (the last pin stays k2).
        let mut replayed = sealed.clone();
        replayed.push(sealed[0].clone());
        let problem = verify_ledger(&replayed, None).expect_err("a copy");
        assert!(problem.contains("copy"), "{problem}");
        let (trusted, _) = trusted_entries(&replayed, Some(&key(1)));
        let mut state = PluginState::default();
        state.adopt_ledger(&trusted);
        assert_eq!(state.publishers[&id].pinned(), Some(Some("k2")));
        assert_eq!(trusted_entries(&replayed, None).0, sealed, "unkeyed too");
        // The same code on other bytes (a rewritten copy).
        let mut recoded = appended(&sealed, pin("c", "cc"), None);
        *recoded.chaining_mut().2 = sealed[1].mac().map(str::to_owned);
        let mut ledger = sealed.clone();
        ledger.push(recoded);
        assert!(
            verify_ledger(&ledger, None)
                .expect_err("a copied code")
                .contains("code")
        );
        // Placed elsewhere than it says, or forking off an earlier entry.
        let mut moved = appended(&sealed, pin("c", "cc"), Some(&key(1)));
        moved.place(ledger_tip(&sealed), 1);
        moved.seal(&key(1));
        let mut ledger = sealed.clone();
        ledger.push(moved);
        assert!(
            verify_ledger(&ledger, None)
                .expect_err("moved")
                .contains("position")
        );
        let mut fork = pin("c", "cc");
        fork.place(entry_hash(&sealed[0]), 3);
        fork.seal(&key(1));
        let mut ledger = sealed.clone();
        ledger.push(fork);
        assert!(
            verify_ledger(&ledger, None)
                .expect_err("a fork")
                .contains("fork")
        );
        assert_eq!(trusted_entries(&ledger, Some(&key(1))), (sealed.clone(), 0));
    }

    #[test]
    fn entries_written_before_positions_follow_the_earlier_rule_until_the_upgrade() {
        let old = legacy(vec![pin("a", "k1"), pin("a", "k2")], Some(&key(1)));
        assert!(
            old.iter()
                .all(|entry| entry.authentic(&key(1)) && entry.seq().is_none())
        );
        assert!(verify_ledger(&old, None).is_ok());
        assert!(needs_upgrade(&old) && !needs_upgrade(&[]));
        // The earlier rule allowed forks; a copy is tampering even there.
        let mut fork = pin("b", "bb");
        *fork.chaining_mut().0 = Some(entry_hash(&old[0]));
        let mut forked = old.clone();
        forked.push(fork);
        assert!(
            verify_ledger(&forked, None).is_ok(),
            "a fork in the older entries"
        );
        let mut copied = old.clone();
        copied.push(old[0].clone());
        assert!(verify_ledger(&copied, None).is_err());
        let mut dangling = pin("b", "bb");
        *dangling.chaining_mut().0 = Some("nothing".into());
        let mut ledger = old.clone();
        ledger.push(dangling);
        assert!(verify_ledger(&ledger, None).is_err());
        // The switch is recorded once; a positioned entry without it is tampering.
        let unmarked = [
            old.clone(),
            vec![appended(&old, pin("c", "cc"), Some(&key(1)))],
        ]
        .concat();
        assert!(
            verify_ledger(&unmarked, None)
                .expect_err("no marker")
                .contains("upgrade")
        );
        let marker = LedgerEntry::Upgraded {
            entries: 2,
            digest: head_of(&old),
            prev: None,
            seq: None,
            mac: None,
        };
        let mut upgraded = old.clone();
        upgraded.push(appended(&upgraded, marker, Some(&key(1))));
        upgraded.push(appended(&upgraded, pin("c", "cc"), Some(&key(1))));
        assert!(verify_ledger(&upgraded, None).is_ok());
        assert!(!needs_upgrade(&upgraded));
        assert_eq!(trusted_entries(&upgraded, Some(&key(1))).1, 0);
        // An older-format entry after the switch: tampering, not replayed.
        let mut late = pin("a", "k1");
        *late.chaining_mut().0 = Some(ledger_tip(&upgraded));
        late.seal(&key(1));
        let mut ledger = upgraded.clone();
        ledger.push(late);
        assert!(
            verify_ledger(&ledger, None)
                .expect_err("late")
                .contains("no position")
        );
        let (trusted, _) = trusted_entries(&ledger, Some(&key(1)));
        let mut state = PluginState::default();
        state.adopt_ledger(&trusted);
        assert_eq!(
            state.publishers[&Identifier::new("a").expect("id")].pinned(),
            Some(Some("k2"))
        );
        // A positioned code never verifies an older-format entry, nor the reverse.
        let mut repositioned = old[0].clone();
        *repositioned.chaining_mut().1 = Some(0);
        assert!(!repositioned.authentic(&key(1)));
        // An unchained first entry is allowed by the earlier rule, but not after a chained one.
        let mut first = pin("z", "zz");
        first.seal(&key(1));
        let mut ledger = vec![first.clone()];
        ledger.extend(old.clone());
        assert!(verify_ledger(&ledger, None).is_ok());
        let mut ledger = old.clone();
        ledger.push(first);
        assert!(
            verify_ledger(&ledger, None)
                .expect_err("unchained")
                .contains("not chained")
        );
    }

    #[test]
    fn an_adoption_rejects_entries_for_good_and_every_entry_describes_itself() {
        let ledger = chained(vec![pin("a", "aa"), pin("a", "evil")], None);
        let rejected = entry_hash(&ledger[1]);
        let mut adopted_ledger = ledger.clone();
        adopted_ledger.push(appended(
            &ledger,
            adopted(&ledger, vec![rejected.to_ascii_uppercase()]),
            Some(&key(1)),
        ));
        let (trusted, untrusted) = trusted_entries(&adopted_ledger, Some(&key(1)));
        assert_eq!(
            (trusted.len(), untrusted),
            (2, 0),
            "rejected: not replayed, not counted"
        );
        let mut state = PluginState::default();
        state.adopt_ledger(&trusted);
        assert_eq!(
            state.publishers[&Identifier::new("a").expect("id")].pinned(),
            Some(Some("aa"))
        );
        let id = Identifier::new("a").expect("id");
        for entry in [
            pin("a", "aa"),
            LedgerEntry::Binding {
                id: id.clone(),
                manifest_sha256: "m".into(),
                contents_sha256: "c".into(),
                signer: None,
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Ambiguous {
                id: id.clone(),
                manifest_sha256: "m".into(),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Revocation {
                key: "k".into(),
                reason: "r".into(),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Exemption {
                id: id.clone(),
                contents_sha256: "c".into(),
                key: Some("k".into()),
                reason: "r".into(),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Seen {
                id: id.clone(),
                contents_sha256: "c".into(),
                at: 1,
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Soak {
                id: id.clone(),
                contents_sha256: "c".into(),
                since: Some(1),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Soak {
                id: id.clone(),
                contents_sha256: "c".into(),
                since: None,
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Upgraded {
                entries: 1,
                digest: String::new(),
                prev: None,
                seq: None,
                mac: None,
            },
            adopted(&ledger, Vec::new()),
        ] {
            assert!(!entry.describe().is_empty());
            assert!(!entry.marks_upgrade(5, "x"));
        }
    }

    #[test]
    fn soak_clocks_start_once_reset_and_replay_from_the_ledger() {
        let id = Identifier::new("a").expect("id");
        let mut state = PluginState::default();
        assert!(!state.reset_soak(&id, "C", false), "nothing to reset");
        assert_eq!(state.start_soak(&id, "C", 5).since, Some(5));
        assert_eq!(
            state.start_soak(&id, "c", 9).since,
            Some(5),
            "a running clock keeps its start"
        );
        assert!(state.reset_soak(&id, "c", false));
        assert!(!state.reset_soak(&id, "c", true), "already reset");
        let restarted = state.start_soak(&id, "c", 20);
        assert_eq!((restarted.since, restarted.reset), (Some(20), true));
        assert!(state.reset_soak(&id, "d", true), "marked without a clock");
        assert_eq!(state.soak_clocks["d"].since, None);
        // The ledger records every change; replaying it gives the same clocks.
        let mut steps = PluginState::default();
        let mut entries = Vec::new();
        for change in [
            |state: &mut PluginState, id: &Identifier| {
                state.start_soak(id, "c", 5);
            },
            |state: &mut PluginState, id: &Identifier| {
                state.reset_soak(id, "c", false);
            },
            |state: &mut PluginState, id: &Identifier| {
                state.start_soak(id, "c", 20);
                state.reset_soak(id, "d", true);
            },
        ] {
            let mut next = steps.clone();
            change(&mut next, &id);
            entries.extend(next.ledger_since(&steps));
            steps = next;
        }
        assert_eq!(steps.soak_clocks, state.soak_clocks);
        let mut replayed = PluginState::default();
        replayed.adopt_ledger(&entries);
        assert_eq!(replayed.soak_clocks, state.soak_clocks);
        assert!(state.unledgered_ids(&replayed).is_empty());
    }

    #[test]
    fn replay_keeps_the_first_sighting_and_ambiguity() {
        let id = Identifier::new("a").expect("id");
        let entries = vec![
            LedgerEntry::Seen {
                id: id.clone(),
                contents_sha256: "AB".into(),
                at: 5,
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Seen {
                id: id.clone(),
                contents_sha256: "ab".into(),
                at: 1,
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Binding {
                id: id.clone(),
                manifest_sha256: "m1".into(),
                contents_sha256: "c1".into(),
                signer: None,
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Ambiguous {
                id: id.clone(),
                manifest_sha256: "M1".into(),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Ambiguous {
                id: id.clone(),
                manifest_sha256: "m2".into(),
                prev: None,
                seq: None,
                mac: None,
            },
            LedgerEntry::Adopted {
                entries: 0,
                digest: String::new(),
                rejected: Vec::new(),
                prev: None,
                seq: None,
                mac: None,
            },
        ];
        let mut state = PluginState::default();
        state.adopt_ledger(&entries);
        assert_eq!(state.first_seen["ab"].at, 5, "the first sighting wins");
        let manifests = &state.publishers[&id].manifests;
        assert!(
            manifests.iter().all(|binding| binding.ambiguous),
            "{manifests:?}"
        );
        assert_eq!(manifests.len(), 2);
        // The first sighting is a ledger fact like the others.
        let since = state.ledger_since(&PluginState::default());
        assert!(
            since
                .iter()
                .any(|entry| matches!(entry, LedgerEntry::Seen { at: 5, .. }))
        );
        assert_eq!(
            state.unledgered_ids(&PluginState::default()),
            BTreeSet::from([id])
        );
    }

    #[tokio::test]
    async fn a_ledger_key_is_adopted_once_and_only_where_a_ledger_is_kept() {
        assert!(matches!(
            adopt_ledger_key(&LoadOnly, &key(1), None).await,
            Err(Error::Conflict(_))
        ));
        assert!(
            !ledger_adoption_needed(&LoadOnly, &key(1))
                .await
                .expect("checks")
        );
        let root = tempfile::tempdir().expect("tempdir");
        let store = JsonFileStateStore::new(root.path().join("state.json"));
        assert!(
            !ledger_adoption_needed(&store, &key(1))
                .await
                .expect("checks"),
            "empty"
        );
        store
            .append_ledger(&chained(vec![pin("a", "aa")], None))
            .await
            .expect("appends");
        assert!(
            ledger_adoption_needed(&store, &key(1))
                .await
                .expect("checks")
        );
        // No anchor: every entry is surplus and needs the administrator's decision.
        assert!(matches!(
            adopt_ledger_key(&store, &key(1), None).await,
            Err(Error::Conflict(_))
        ));
        let surplus = ledger_adoption_surplus(&store, None).await.expect("lists");
        assert_eq!(surplus.len(), 1);
        let twice = AdoptionDecision {
            accept: vec![surplus[0].entry_sha256.clone()],
            reject: vec![surplus[0].entry_sha256.clone()],
        };
        assert!(matches!(
            adopt_ledger_key_decided(&store, &key(1), None, &twice).await,
            Err(Error::Conflict(_))
        ));
        let decision = AdoptionDecision {
            accept: vec![surplus[0].entry_sha256.to_ascii_uppercase()],
            reject: Vec::new(),
        };
        let adoption = adopt_ledger_key_decided(&store, &key(1), None, &decision)
            .await
            .expect("adopts");
        assert_eq!(adoption.vouched.entries, 1);
        assert_eq!(adoption.accepted, [surplus[0].entry_sha256.clone()]);
        assert!(matches!(
            ledger_adoption_surplus(&LoadOnly, None).await,
            Err(Error::Conflict(_))
        ));
        assert!(
            !ledger_adoption_needed(&store, &key(1))
                .await
                .expect("checks")
        );
        assert!(matches!(
            adopt_ledger_key(&store, &key(2), None).await,
            Err(Error::Conflict(_))
        ));
        // A broken chain is never adopted.
        let other = JsonFileStateStore::new(root.path().join("other.json"));
        let mut broken = pin("a", "aa");
        broken.place("nothing".into(), 0);
        other.append_ledger(&[broken]).await.expect("appends");
        assert!(matches!(
            adopt_ledger_key(&other, &key(1), None).await,
            Err(Error::Conflict(_))
        ));
        assert!(
            LedgerEntry::Revocation {
                key: "k".into(),
                reason: "r".into(),
                prev: None,
                seq: None,
                mac: None,
            }
            .plugin()
            .is_none()
        );
    }
}
