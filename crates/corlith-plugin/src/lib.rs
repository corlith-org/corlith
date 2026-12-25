//! The plugin system: third-party WebAssembly components with no ambient authority.
//!
//! * [`Manifest`] (`plugin.toml`) is the complete static registration of a plugin, and
//!   [`Capability`] the unit of authority an administrator grants.
//! * [`package`] reads, writes, signs and verifies `.tar.gz` plugin packages with safe,
//!   bounded extraction.
//! * [`Runtime`] is the wasmtime sandbox (fresh store per call, fuel, memory ceiling,
//!   wall-clock deadline, locked-down WASI, coarse clocks, optional verified compile
//!   cache); the capability broker sits in front of every host import and is the only path
//!   to the [`Host`] trait.
//! * [`interface`] lists the supported versions of the plugin interface; a component built
//!   against the current or an earlier one runs side by side.
//! * [`PluginManager`] installs, enables, disables, upgrades, rolls back and calls
//!   plugins, wiring their hooks into the [`HookBus`](corlith_core::HookBus) and their
//!   permissions into the [`PermissionRegistry`](corlith_core::PermissionRegistry), and
//!   enforces package dependencies ([`deps`]).
//! * [`admission`] is admission control in front of the sandbox: per-plugin, per-principal-
//!   class budgets, gates and breakers, shared lanes per hook class and the decision cache
//!   that keeps restriction hooks from becoming a denial lever.
//! * [`hook_policy`] decides which hooks a plugin may receive with its capabilities, what
//!   it sees of them, what its reply may change and what a failed delivery means to the
//!   caller ([`FAILURE_TABLE`]); [`response`] hardens what a plugin route answers; [`config`] applies the manifest's
//!   configuration schema; [`assets`] serves a package's `assets/` safely.
//! * [`catalogue`] is the signed list of plugins a site can browse.
//! * [`archive`] is the one hardened, policy-parameterised `.tar.gz` reader; [`sbom`]
//!   validates a package's signed software bill of materials.
//! * [`records`], [`services`], [`packages`], [`content`], [`visitors`], [`admin`] and [`outside`] define what the services of interface 0.3 exchange, and
//!   [`host_services`] the traits that implement them.
//! * [`ui`] is the declarative UI document format plugin routes return.

#[path = "../../../sdk/corlith-plugin-sdk/src/admin.rs"]
pub mod admin;
pub mod admin_features;
pub mod admission;
pub mod archive;
pub mod assets;
mod bindings;
mod broker;
pub mod capability;
pub mod catalogue;
mod compat;
pub mod config;
#[path = "../../../sdk/corlith-plugin-sdk/src/content.rs"]
pub mod content;
pub mod declared;
mod declared_content;
mod declared_outside;
pub mod declared_packages;
mod declared_public;
pub mod deps;
pub mod fetch;
mod guard;
pub mod hook_policy;
pub mod host;
pub mod host_services;
pub mod interface;
mod invoker;
pub mod limits;
pub mod manager;
pub mod manifest;
pub mod net;
#[path = "../../../sdk/corlith-plugin-sdk/src/outside.rs"]
pub mod outside;
pub mod package;
#[path = "../../../sdk/corlith-plugin-sdk/src/packages.rs"]
pub mod packages;
#[path = "../../../sdk/corlith-plugin-sdk/src/personal.rs"]
pub mod personal;
#[path = "../../../sdk/corlith-plugin-sdk/src/records.rs"]
pub mod records;
pub mod response;
pub mod restriction;
pub mod runtime;
pub mod sbom;
pub mod scope;
#[path = "../../../sdk/corlith-plugin-sdk/src/services.rs"]
pub mod services;
pub mod state;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod turns;
pub mod ui;
#[path = "../../../sdk/corlith-plugin-sdk/src/visitors.rs"]
pub mod visitors;

pub use admission::{AdmissionStats, Clock, ManualClock, PrincipalClass, SystemClock};
pub use assets::PluginAsset;
pub use broker::codes;
pub use capability::{Capability, HostName, Weight};
pub use declared::{Audience, Declared, GRANTABLE_ROLES, Piece, PieceCache, Schedule, is_notable};
pub use hook_policy::{
    FAILURE_TABLE, Failure, FailureRule, HookClass, HookPolicy, HookReview, OnFailure,
    RestrictionHook,
};
pub use host::{Host, LogLevel, OutboundRequest, OutboundResponse};
pub use host_services::{
    AskedItem, Callee, ContentService, DataService, HostServices, MailJobsService, MediaReach,
    NoServices, OutsideService, PackagesService, RecordsService, ServiceResult, VisitorsService,
};
pub use interface::InterfaceVersion;
pub use limits::{ArchiveLimits, Limits};
pub use manager::{
    BindingState, CandidateSummary, CapabilityReview, DECISION_INVALIDATING_EVENTS,
    DEFAULT_RETAINED_VERSIONS, DRAWN_HEADER, DisableConfirmation, FailedProbation, InstallDecision,
    InstallGate, InstallGateRef, InstallPolicy, InstallRefusal, InstallReview, InstalledPlugin,
    InstalledVersion, LEDGER_ADOPTION_PENDING, LEDGER_KEY_MISSING, MainPage, ManagerOptions,
    PluginManager, PluginPrincipal, PluginRequest, PluginResponse, PluginReview, PluginServices,
    ProbationEvent, REFUSED_WHILE_ADOPTION_PENDING, RecoverableVersion, RecoveryDecision,
    RecoveryRecord, ReleaseAgePolicy, SubtypeBinding, SubtypeSubscriber, ThemeFiles, TrustAnchors,
    UndatedRelease,
};
pub use manifest::{Manifest, Method, PackageKind};
pub use package::{
    Package, ReleaseAttestation, RotationStatement, SignatureFile, Verification, generate_keypair,
    pack, sign_package, unpack_to, verify,
};
pub use response::{TypedReply, WebhookReply};
pub use runtime::{CachedArtifact, CompileCacheStats, FORM_ERROR_FIELD, Runtime};
pub use sbom::Sbom;
pub use scope::{Acting, NestedCall, RequestScope};
pub use state::{
    AdoptionDecision, Exemption, FirstSeen, JsonFileStateStore, LEDGER_GENESIS, LedgerAdoption,
    LedgerEntry, LedgerHead, LedgerKey, ManifestBinding, PinReason, PluginRecord, PluginState,
    PluginStateStore, PluginStatus, PublisherChange, PublisherLedger, PublisherPin,
    RetainedVersion, SoakClock, StagedCandidate, SurplusEntry, adopt_ledger_key,
    adopt_ledger_key_decided, consent_digest, entry_hash, ledger_adoption_needed,
    ledger_adoption_surplus, verify_ledger,
};
pub use ui::{UI_CONTENT_TYPE, UiDocument};
