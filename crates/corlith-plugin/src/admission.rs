//! Admission control in front of the sandbox, per site: who may run plugin code, when,
//! and what it costs whom.
//!
//! **The rule.** Resource controls can never be driven by one population of callers
//! against another: a plugin's time budget, concurrency, circuit breaker and decision
//! cache are *partitioned* by the class of principal the call is made for
//! ([`PrincipalClass`]), and the shared capacity is split into lanes so that no hook class
//! can starve another. A refusal (`busy`, `budget`, `suspended`) is therefore always the
//! consequence of the same plugin's own load *in the same partition*, never of another
//! plugin's load and never of another partition's traffic.
//!
//! **Order of admission for one call** ([`crate::invoker`]):
//!
//! 1. the decision cache (restriction-class hooks only, see [`DecisionCache`]): a fresh
//!    decision for the same hook, delivered payload and principal class answers without
//!    running any plugin code;
//! 2. the partition's circuit breaker (open: `suspended`);
//! 3. the partition's own gate (bounded running + queued; full: `busy`, the plugin's own
//!    load);
//! 4. the partition's time budget, checked *after* the call has a running slot and
//!    counting the time of the calls still in flight, so queued work cannot overshoot it
//!    (`budget`);
//! 5. the shared lane of the hook class: restriction, veto and alter hooks have a
//!    reserved lane per partition that only *waits* (it never refuses, and waiting is not
//!    charged); page decoration (`page.props`) and plugin routes share one lane that
//!    refuses at once when full (`busy`, which skips decoration and is never charged);
//!    notifications have a lane of their own and run off the caller's path in a bounded
//!    per-plugin background lane (at most [`Limits::max_background_calls_per_plugin`],
//!    drops counted per plugin);
//! 6. the call, its wall-clock time charged to the partition's budget (time spent waiting
//!    in a shared lane is not), and its outcome to the partition's breaker.
//!
//! **Partitions and shares.** Of [`Limits::call_budget`] per interval each plugin gets:
//! anonymous 40 %, unattributed 20 % (hooks whose payload does not say who triggered
//! them), authenticated 20 %, privileged (administrators and the system) 20 %. Each
//! partition has its own gate of [`Limits::max_concurrent_calls_per_plugin`] running and
//! [`Limits::max_queued_calls_per_plugin`] queued calls, its own breaker and its own
//! budget. The class comes from the caller ([`PrincipalClass::of_payload`]: the
//! `principal_class` key the kernel may set, else the principal `context` or `account`
//! the payload already carries); this crate never invents identity.
//!
//! **The resulting bound.** With an `access` plugin taking `t` per call, anonymous
//! traffic of *any* rate `N` is charged only to the anonymous partition: once it has used
//! 40 % of the budget its uncached anonymous checks are denied (fail closed) for the rest
//! of the interval, but an administrator's check is admitted as long as privileged traffic
//! itself stays within the privileged share — with the defaults (20 s per 10 s, `t` = 10
//! ms) that is 400 privileged checks per 10 s, independent of `N` — and identical
//! anonymous checks (a popular page) cost at most one plugin call per
//! [`Limits::decision_ttl`] each. Proved by
//! `tests/review3.rs::t4_anonymous_load_never_denies_an_administrator` (an `access`
//! plugin taking 10 ms, 300 anonymous requests per second for 10 s, injected time).
//!
//! **Lifetime.** The admission state of a site (keyed by its plugin directory) lives in
//! the [`Runtime`](crate::Runtime) and outlives the managers built on it: rebuilding the
//! manager when the stored state changes, disabling and re-enabling a plugin or swapping
//! its version never resets a misbehaving plugin's breaker, budget or counters.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use corlith_core::{Error, MachineName, Result};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::guard::{Breaker, Budget, Gate, Pass};
use crate::limits::Limits;

/// Where admission control reads the time. Injected in tests ([`ManualClock`]); the
/// default is [`SystemClock`].
pub trait Clock: Send + Sync + std::fmt::Debug {
    fn now(&self) -> Instant;
}

/// The monotonic system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A clock that only moves when told to (tests and simulations).
#[derive(Debug)]
pub struct ManualClock {
    origin: Instant,
    offset: Mutex<Duration>,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ManualClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
        }
    }

    fn offset(&self) -> std::sync::MutexGuard<'_, Duration> {
        self.offset.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Move the clock forward by `by`.
    pub fn advance(&self, by: Duration) {
        let mut offset = self.offset();
        *offset = offset.saturating_add(by);
    }

    /// Set the clock to `since_origin` after its creation (may move it back: a
    /// simulation of overlapping calls sets each call's start explicitly).
    pub fn set(&self, since_origin: Duration) {
        *self.offset() = since_origin;
    }

    /// How far the clock has moved since its creation.
    pub fn elapsed(&self) -> Duration {
        *self.offset()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        self.origin + *self.offset()
    }
}

/// Who a call is made for, as far as admission control is concerned (never an
/// identity). The caller says it; see [`of_payload`](Self::of_payload).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalClass {
    /// Nobody is signed in.
    Anonymous,
    /// A signed-in account without administrative rights.
    Authenticated,
    /// A site administrator.
    Administrator,
    /// The system itself (command line, jobs, migrations).
    System,
    /// The payload does not say who triggered the call.
    Unattributed,
}

impl PrincipalClass {
    /// The payload key a caller sets to state the class explicitly (`"anonymous"`,
    /// `"authenticated"`, `"administrator"` or `"system"`). It is never delivered to a
    /// plugin without `visitor:read`.
    pub const KEY: &'static str = "principal_class";

    /// The class of the principal a hook payload is evaluated for:
    ///
    /// 1. the explicit [`KEY`](Self::KEY) (an unknown value counts as anonymous);
    /// 2. a principal `context` (`kind: "principal"`): `admin: true` is an administrator,
    ///    a non-null `account` authenticated, otherwise anonymous; `kind: "system"` is the
    ///    system; any other context (a plugin's own query) is unattributed;
    /// 3. a top-level `account` key: `null` anonymous, otherwise authenticated;
    /// 4. otherwise unattributed.
    pub fn of_payload(payload: &Value) -> Self {
        if let Some(explicit) = payload.get(Self::KEY) {
            return explicit
                .as_str()
                .and_then(Self::parse)
                .unwrap_or(Self::Anonymous);
        }
        if let Some(Value::Object(context)) = payload.get("context") {
            return match context.get("kind").and_then(Value::as_str) {
                Some("principal") => {
                    if context.get("admin") == Some(&Value::Bool(true)) {
                        Self::Administrator
                    } else if context.get("account").is_some_and(|a| !a.is_null()) {
                        Self::Authenticated
                    } else {
                        Self::Anonymous
                    }
                }
                Some("system") => Self::System,
                _ => Self::Unattributed,
            };
        }
        match payload.get("account") {
            Some(Value::Null) => Self::Anonymous,
            Some(_) => Self::Authenticated,
            None => Self::Unattributed,
        }
    }

    /// The class named `text`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "anonymous" => Some(Self::Anonymous),
            "authenticated" => Some(Self::Authenticated),
            "administrator" => Some(Self::Administrator),
            "system" => Some(Self::System),
            _ => None,
        }
    }

    pub(crate) fn partition(self) -> Partition {
        match self {
            Self::Anonymous => Partition::Anonymous,
            Self::Unattributed => Partition::Unattributed,
            Self::Authenticated => Partition::Authenticated,
            Self::Administrator | Self::System => Partition::Privileged,
        }
    }
}

/// One share of a plugin's admission state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Partition {
    Anonymous,
    Unattributed,
    Authenticated,
    Privileged,
}

impl Partition {
    pub(crate) const ALL: [Partition; 4] = [
        Self::Anonymous,
        Self::Unattributed,
        Self::Authenticated,
        Self::Privileged,
    ];

    fn index(self) -> usize {
        match self {
            Self::Anonymous => 0,
            Self::Unattributed => 1,
            Self::Authenticated => 2,
            Self::Privileged => 3,
        }
    }

    /// Percent of the plugin's call budget.
    fn share(self) -> u32 {
        match self {
            Self::Anonymous => 40,
            Self::Unattributed | Self::Authenticated | Self::Privileged => 20,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::Unattributed => "unattributed",
            Self::Authenticated => "authenticated",
            Self::Privileged => "privileged",
        }
    }
}

/// Which shared capacity a call uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    /// Restriction, veto and alter hooks: reserved per partition, waits, never refuses.
    Critical(Partition),
    /// Page decoration, read-only direct calls and plugin routes: refuses when full.
    Decoration,
    /// Notifications and read-only deliveries (off the caller's path): waits.
    Background,
}

/// A held place in a shared lane.
pub(crate) enum LanePass {
    Permit(#[allow(dead_code)] OwnedSemaphorePermit),
    Gate(#[allow(dead_code)] Pass),
}

/// The shared capacity of one site, split into lanes.
struct Lanes {
    critical: [Arc<Semaphore>; 4],
    decoration: Gate,
    background: Arc<Semaphore>,
}

impl Lanes {
    fn new(limits: &Limits) -> Self {
        let size = (limits.max_concurrent_calls / 6).max(1);
        let critical = || Arc::new(Semaphore::new(size));
        Self {
            critical: [critical(), critical(), critical(), critical()],
            decoration: Gate::new(
                "page decoration and plugin routes of all plugins",
                size,
                (limits.max_queued_calls / 6).max(1),
            ),
            background: Arc::new(Semaphore::new(size)),
        }
    }

    async fn enter(&self, lane: Lane) -> Result<LanePass> {
        let wait = |semaphore: &Arc<Semaphore>| semaphore.clone().acquire_owned();
        match lane {
            Lane::Critical(partition) => wait(&self.critical[partition.index()])
                .await
                .map(LanePass::Permit)
                .map_err(Error::internal),
            Lane::Background => wait(&self.background)
                .await
                .map(LanePass::Permit)
                .map_err(Error::internal),
            Lane::Decoration => self.decoration.enter().await.map(LanePass::Gate),
        }
    }
}

/// One partition of one plugin's admission state.
pub(crate) struct PartitionGuard {
    pub(crate) own: Gate,
    pub(crate) budget: Budget,
    pub(crate) breaker: Breaker,
}

/// What admission control has done to one plugin (see [`PluginManager::admission_stats`](crate::PluginManager::admission_stats)).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AdmissionStats {
    /// Background deliveries (notifications, read-only deliveries) dropped because this
    /// plugin's own background lane or queue was full.
    pub dropped_background: u64,
    /// Calls refused because this plugin's own queue (in the caller's partition) was full.
    pub refused_busy: u64,
    /// Calls refused because this plugin used its time budget (in the caller's partition).
    pub refused_budget: u64,
    /// Calls refused because this plugin's breaker (in the caller's partition) was open.
    pub refused_suspended: u64,
    /// Restriction-class deliveries answered from the decision cache.
    pub cached_decisions: u64,
    /// Failed deliveries answered with a stale cached decision instead of failing.
    pub stale_decisions: u64,
    /// Partitions whose breaker is open now.
    pub open_breakers: Vec<String>,
}

/// Admission state of one plugin. Outlives version swaps, disabling and manager rebuilds.
pub(crate) struct PluginGuard {
    partitions: [PartitionGuard; 4],
    pub(crate) background: Arc<Semaphore>,
    background_size: u32,
    pub(crate) decisions: DecisionCache,
    pub(crate) dropped_background: AtomicU64,
    pub(crate) refused_busy: AtomicU64,
    pub(crate) refused_budget: AtomicU64,
    pub(crate) refused_suspended: AtomicU64,
}

impl PluginGuard {
    fn new(plugin: &str, limits: &Limits, clock: &dyn Clock) -> Self {
        let partition = |partition: Partition| PartitionGuard {
            own: Gate::new(
                format!("plugin `{plugin}`, {} calls", partition.name()),
                limits.max_concurrent_calls_per_plugin,
                limits.max_queued_calls_per_plugin,
            ),
            budget: Budget::new(
                limits.call_budget * partition.share() / 100,
                limits.call_budget_interval,
                clock.now(),
            ),
            breaker: Breaker::new(limits.breaker_threshold, limits.breaker_cooldown),
        };
        let background_size = u32::try_from(
            limits
                .max_background_calls_per_plugin
                .min(limits.max_background_calls)
                .max(1),
        )
        .unwrap_or(u32::MAX);
        Self {
            partitions: Partition::ALL.map(partition),
            background: Arc::new(Semaphore::new(background_size as usize)),
            background_size,
            decisions: DecisionCache::new(limits),
            dropped_background: AtomicU64::new(0),
            refused_busy: AtomicU64::new(0),
            refused_budget: AtomicU64::new(0),
            refused_suspended: AtomicU64::new(0),
        }
    }

    pub(crate) fn partition(&self, partition: Partition) -> &PartitionGuard {
        &self.partitions[partition.index()]
    }

    /// Whether any partition's breaker is open now.
    pub(crate) fn suspended(&self, now: Instant) -> bool {
        self.partitions
            .iter()
            .any(|partition| partition.breaker.is_open(now))
    }

    fn stats(&self, now: Instant) -> AdmissionStats {
        AdmissionStats {
            dropped_background: self.dropped_background.load(Ordering::Relaxed),
            refused_busy: self.refused_busy.load(Ordering::Relaxed),
            refused_budget: self.refused_budget.load(Ordering::Relaxed),
            refused_suspended: self.refused_suspended.load(Ordering::Relaxed),
            cached_decisions: self.decisions.hits.load(Ordering::Relaxed),
            stale_decisions: self.decisions.stale_hits.load(Ordering::Relaxed),
            open_breakers: Partition::ALL
                .iter()
                .filter(|partition| self.partition(**partition).breaker.is_open(now))
                .map(|partition| partition.name().to_owned())
                .collect(),
        }
    }

    async fn settle(&self) {
        if let Ok(all) = self.background.acquire_many(self.background_size).await {
            drop(all);
        }
    }
}

/// A cached answer of a restriction-class hook: the guest's reply, or its own refusal.
type Decided = std::result::Result<Value, String>;

struct Decision {
    at: Instant,
    entity_type: Option<String>,
    outcome: Decided,
    /// The shared decision epoch the call that made it started in.
    epoch: u64,
}

/// Decisions of one plugin's restriction-class hooks (`access`, `restrict_query`,
/// `validate`, `predelete`), keyed by the hook and the SHA-256 of the payload *as
/// delivered* — the entity (with its revision) or the query, and the minimised principal
/// (so the principal class is part of the key; with `visitor:read` the account too).
///
/// * A *fresh* decision (younger than [`Limits::decision_ttl`]) answers without running
///   the plugin: a popular page costs one call per TTL, not one per view.
/// * When a call fails (busy, budget, breaker, timeout, trap), only a cached *refusal*
///   younger than [`Limits::decision_stale_ttl`] may answer instead: a failure is answered
///   as the failure table says (deny/veto), and the cache may shorten that work but never
///   turns a failure into an allow (a user who makes the plugin fail, say by exhausting
///   their own budget partition, cannot keep an old allow alive).
/// * The key is everything a decision depends on: the plugin version and its contents
///   digest (the invoker's scope), the hook (and with it the scope: entity type, subtype)
///   and the whole payload *as delivered* — the entity id and revision, the query, the
///   minimised principal context. Hashing the delivered payload whole means a new payload
///   field can never be left out of the key.
/// * Every entry carries the shared decision epoch its call started in
///   ([`crate::PluginManager::observe_decision_epoch`]): only entries of the current
///   epoch answer, and a call that was in flight when the epoch moved is not cached.
/// * Invalidation: any change to the payload (an entity's revision, the query, the
///   principal class) is a different key; every state change of the plugin (start, stop,
///   version swap, grant) clears its cache; the kernel clears decisions about an entity
///   type when one of its entities changes
///   ([`PluginManager::invalidate_decisions`](crate::PluginManager::invalidate_decisions)).
/// * Bounded: at most [`Limits::max_cached_decisions`] entries per plugin, replies over
///   16 KiB are not cached.
pub(crate) struct DecisionCache {
    ttl: Duration,
    stale_ttl: Duration,
    max_entries: usize,
    entries: Mutex<HashMap<[u8; 32], Decision>>,
    hits: AtomicU64,
    /// Moves on every [`clear`](Self::clear): a decision whose call started before a
    /// clear is not cached.
    generation: AtomicU64,
    stale_hits: AtomicU64,
}

const MAX_CACHED_REPLY_BYTES: usize = 16 * 1024;

impl DecisionCache {
    fn new(limits: &Limits) -> Self {
        Self {
            ttl: limits.decision_ttl,
            stale_ttl: limits.decision_stale_ttl.max(limits.decision_ttl),
            max_entries: limits.max_cached_decisions,
            entries: Mutex::new(HashMap::new()),
            hits: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            stale_hits: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], Decision>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cache key of `hook` delivered with `delivered`.
    pub(crate) fn key(scope: &str, hook: &str, delivered: &Value) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(b"corlith-plugin-decision-v2\0");
        hasher.update(scope.as_bytes());
        hasher.update(b"\0");
        hasher.update(hook.as_bytes());
        hasher.update(b"\0");
        hasher.update(delivered.to_string().as_bytes());
        hasher.finalize().into()
    }

    fn within(&self, key: &[u8; 32], now: Instant, age: Duration, epoch: u64) -> Option<Decided> {
        if self.max_entries == 0 || age.is_zero() {
            return None;
        }
        self.lock()
            .get(key)
            .filter(|decision| {
                decision.epoch == epoch && now.saturating_duration_since(decision.at) < age
            })
            .map(|decision| decision.outcome.clone())
    }

    /// A decision younger than the TTL.
    pub(crate) fn fresh(&self, key: &[u8; 32], now: Instant, epoch: u64) -> Option<Decided> {
        let found = self.within(key, now, self.ttl, epoch);
        if found.is_some() {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }
        found
    }

    /// A *refusal* younger than the stale TTL (only when a call failed): a cached allow
    /// never answers for a failed call.
    pub(crate) fn stale_refusal(&self, key: &[u8; 32], now: Instant, epoch: u64) -> Option<String> {
        let found = self
            .within(key, now, self.stale_ttl, epoch)
            .and_then(|decided| decided.err());
        if found.is_some() {
            self.stale_hits.fetch_add(1, Ordering::Relaxed);
        }
        found
    }

    /// [`put`](Self::put), unless decisions were forgotten since `generation` (the call
    /// that made it started before a [`clear`](Self::clear)).
    pub(crate) fn put_since(
        &self,
        generation: u64,
        key: [u8; 32],
        entity_type: Option<&str>,
        outcome: Decided,
        now: Instant,
        epoch: u64,
    ) {
        self.insert(Some(generation), key, entity_type, outcome, now, epoch);
    }

    #[cfg(test)]
    pub(crate) fn put(
        &self,
        key: [u8; 32],
        entity_type: Option<&str>,
        outcome: Decided,
        now: Instant,
        epoch: u64,
    ) {
        self.insert(None, key, entity_type, outcome, now, epoch);
    }

    fn insert(
        &self,
        generation: Option<u64>,
        key: [u8; 32],
        entity_type: Option<&str>,
        outcome: Decided,
        now: Instant,
        epoch: u64,
    ) {
        if self.max_entries == 0 || self.ttl.is_zero() {
            return;
        }
        let size = match &outcome {
            Ok(value) => value.to_string().len(),
            Err(message) => message.len(),
        };
        if size > MAX_CACHED_REPLY_BYTES {
            return;
        }
        let mut entries = self.lock();
        if generation.is_some_and(|generation| generation != self.generation()) {
            return;
        }
        if entries.len() >= self.max_entries && !entries.contains_key(&key) {
            let stale_ttl = self.stale_ttl;
            entries.retain(|_, decision| now.saturating_duration_since(decision.at) < stale_ttl);
            if entries.len() >= self.max_entries
                && let Some(oldest) = entries
                    .iter()
                    .min_by_key(|(_, decision)| decision.at)
                    .map(|(key, _)| *key)
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            key,
            Decision {
                at: now,
                entity_type: entity_type.map(str::to_owned),
                outcome,
                epoch,
            },
        );
    }

    /// How many times decisions were forgotten.
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Forget every decision (`None`) or those about one entity type.
    pub(crate) fn clear(&self, entity_type: Option<&str>) {
        let mut entries = self.lock();
        self.generation.fetch_add(1, Ordering::SeqCst);
        match entity_type {
            None => entries.clear(),
            Some(entity_type) => {
                entries.retain(|_, decision| decision.entity_type.as_deref() != Some(entity_type));
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().len()
    }
}

/// Compilations a signer's packages may cause per hour (staging hygiene).
pub(crate) const STAGING_COMPILES_PER_HOUR: u32 = 12;

/// The admission state of one site (plugin directory), shared by every manager opened on
/// it in this process.
pub(crate) struct SiteAdmission {
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) limits: Limits,
    lanes: Lanes,
    guards: Mutex<HashMap<MachineName, Arc<PluginGuard>>>,
    /// Plugins whose denying stubs are registered on the bus in this process.
    pub(crate) held: Mutex<BTreeSet<MachineName>>,
    /// Package compilations per signer key in the current hour: `(window start, count)`.
    staging: Mutex<HashMap<String, (Instant, u32)>>,
    /// The shared decision epoch this process last observed.
    epoch: AtomicU64,
    /// Woken whenever a version fails its probation in this process (ninth review Z3), so
    /// the application records the rollback at once, under its authority gate, whether or
    /// not this process runs workers.
    pub(crate) probation_tripped: Arc<tokio::sync::Notify>,
}

impl std::fmt::Debug for SiteAdmission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiteAdmission")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl SiteAdmission {
    pub(crate) fn new(limits: Limits, clock: Arc<dyn Clock>) -> Self {
        Self {
            lanes: Lanes::new(&limits),
            clock,
            limits,
            guards: Mutex::new(HashMap::new()),
            held: Mutex::new(BTreeSet::new()),
            staging: Mutex::new(HashMap::new()),
            epoch: AtomicU64::new(0),
            probation_tripped: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    fn guards(&self) -> std::sync::MutexGuard<'_, HashMap<MachineName, Arc<PluginGuard>>> {
        self.guards.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The admission state of plugin `id` (created on first use, then kept).
    pub(crate) fn guard(&self, id: &MachineName) -> Arc<PluginGuard> {
        self.guards()
            .entry(id.clone())
            .or_insert_with(|| Arc::new(PluginGuard::new(id.as_str(), &self.limits, &*self.clock)))
            .clone()
    }

    pub(crate) async fn enter(&self, lane: Lane) -> Result<LanePass> {
        self.lanes.enter(lane).await
    }

    /// Wait until no background delivery of any plugin of this site is running.
    pub(crate) async fn settle(&self) {
        let guards: Vec<Arc<PluginGuard>> = self.guards().values().cloned().collect();
        for guard in guards {
            guard.settle().await;
        }
    }

    pub(crate) fn stats(&self, id: &MachineName) -> Option<AdmissionStats> {
        let guard = self.guards().get(id).cloned()?;
        Some(guard.stats(self.now()))
    }

    /// Forget cached decisions of every plugin (`None`) or about one entity type.
    pub(crate) fn invalidate(&self, entity_type: Option<&str>) {
        let guards: Vec<Arc<PluginGuard>> = self.guards().values().cloned().collect();
        for guard in guards {
            guard.decisions.clear(entity_type);
        }
    }

    /// The shared decision epoch this process last observed.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// Adopt the shared decision epoch: when it moved, every cached decision of every
    /// plugin is forgotten. Returns whether it moved.
    pub(crate) fn observe_epoch(&self, epoch: u64) -> bool {
        let moved = self.epoch.swap(epoch, Ordering::SeqCst) != epoch;
        if moved {
            self.invalidate(None);
        }
        moved
    }

    /// Forget the cached decisions of plugin `id` (its state changed).
    pub(crate) fn forget_decisions(&self, id: &MachineName) {
        if let Some(guard) = self.guards().get(id) {
            guard.decisions.clear(None);
        }
    }

    /// Count one package compilation for `signer` (`None`: unsigned); refused beyond
    /// [`STAGING_COMPILES_PER_HOUR`] per signer, so one publisher cannot keep the
    /// compiler busy by uploading candidates.
    pub(crate) fn charge_compile(&self, signer: Option<&str>) -> Result<()> {
        let signer = signer.unwrap_or("unsigned").to_ascii_lowercase();
        let now = self.now();
        let mut staging = self.staging.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = staging.entry(signer.clone()).or_insert((now, 0));
        if now.saturating_duration_since(entry.0) >= Duration::from_secs(3600) {
            *entry = (now, 0);
        }
        if entry.1 >= STAGING_COMPILES_PER_HOUR {
            return Err(Error::conflict(format!(
                "packages signed by {signer} were compiled {STAGING_COMPILES_PER_HOUR} times in \
                 the last hour; try again later"
            )));
        }
        entry.1 += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn principal_classes_come_from_the_payload() {
        let of = |payload: Value| PrincipalClass::of_payload(&payload);
        assert_eq!(
            of(json!({"principal_class": "administrator"})),
            PrincipalClass::Administrator
        );
        assert_eq!(
            of(json!({"principal_class": "root"})),
            PrincipalClass::Anonymous
        );
        assert_eq!(of(json!({"principal_class": 1})), PrincipalClass::Anonymous);
        for (class, text) in [
            (PrincipalClass::Anonymous, "anonymous"),
            (PrincipalClass::Authenticated, "authenticated"),
            (PrincipalClass::System, "system"),
        ] {
            assert_eq!(of(json!({ "principal_class": text })), class);
        }
        let principal = |admin: bool, account: Value| json!({"context": {"kind": "principal", "admin": admin, "account": account}});
        assert_eq!(
            of(principal(true, Value::Null)),
            PrincipalClass::Administrator
        );
        assert_eq!(
            of(principal(false, json!("u"))),
            PrincipalClass::Authenticated
        );
        assert_eq!(of(principal(false, Value::Null)), PrincipalClass::Anonymous);
        assert_eq!(
            of(json!({"context": {"kind": "system"}})),
            PrincipalClass::System
        );
        assert_eq!(
            of(json!({"context": {"kind": "plugin"}})),
            PrincipalClass::Unattributed
        );
        assert_eq!(of(json!({"account": null})), PrincipalClass::Anonymous);
        assert_eq!(of(json!({"account": "u"})), PrincipalClass::Authenticated);
        assert_eq!(
            of(json!({"entity_type": "content"})),
            PrincipalClass::Unattributed
        );
        assert_eq!(PrincipalClass::System.partition(), Partition::Privileged);
        assert_eq!(
            PrincipalClass::Unattributed.partition(),
            Partition::Unattributed
        );
    }

    #[test]
    fn the_decision_cache_is_bounded_and_expires() {
        let clock = ManualClock::new();
        let limits = Limits {
            decision_ttl: Duration::from_secs(5),
            decision_stale_ttl: Duration::from_secs(60),
            max_cached_decisions: 2,
            ..Limits::default()
        };
        let cache = DecisionCache::new(&limits);
        let a = DecisionCache::key("s", "h", &json!({"a": 1}));
        let b = DecisionCache::key("s", "h", &json!({"a": 2}));
        let c = DecisionCache::key("s", "g", &json!({"a": 1}));
        assert_ne!(a, c, "the hook is part of the key");
        assert_ne!(
            a,
            DecisionCache::key("t", "h", &json!({"a": 1})),
            "and the scope"
        );
        cache.put(a, Some("content"), Ok(json!(1)), clock.now(), 0);
        clock.advance(Duration::from_secs(1));
        cache.put(b, Some("user"), Err("no".into()), clock.now(), 0);
        assert_eq!(cache.fresh(&a, clock.now(), 0), Some(Ok(json!(1))));
        assert!(cache.fresh(&a, clock.now(), 1).is_none(), "another epoch");
        cache.put(c, None, Err("also no".into()), clock.now(), 0);
        assert_eq!(cache.len(), 2, "bounded");
        assert!(cache.fresh(&a, clock.now(), 0).is_none(), "the oldest went");
        clock.advance(Duration::from_secs(10));
        assert!(cache.fresh(&b, clock.now(), 0).is_none(), "expired");
        assert_eq!(cache.stale_refusal(&b, clock.now(), 0), Some("no".into()));
        assert!(cache.stale_refusal(&b, clock.now(), 1).is_none());
        cache.clear(Some("user"));
        assert!(cache.stale_refusal(&b, clock.now(), 0).is_none());
        assert!(cache.stale_refusal(&c, clock.now(), 0).is_some());
        cache.put(a, None, Ok(json!(1)), clock.now(), 0);
        assert!(
            cache.stale_refusal(&a, clock.now(), 0).is_none(),
            "a cached allow never answers a failed call"
        );
        cache.put(
            a,
            None,
            Err("x".repeat(MAX_CACHED_REPLY_BYTES + 1)),
            clock.now(),
            0,
        );
        assert!(
            cache.fresh(&a, clock.now(), 0).is_some(),
            "the earlier entry stays"
        );
        cache.clear(None);
        assert_eq!(cache.len(), 0);
        cache.put(
            a,
            None,
            Err("x".repeat(MAX_CACHED_REPLY_BYTES + 1)),
            clock.now(),
            0,
        );
        assert_eq!(cache.len(), 0, "too large to cache");
        let off = DecisionCache::new(&Limits {
            decision_ttl: Duration::ZERO,
            ..Limits::default()
        });
        off.put(a, None, Err("no".into()), clock.now(), 0);
        assert!(
            off.fresh(&a, clock.now(), 0).is_none()
                && off.stale_refusal(&a, clock.now(), 0).is_none()
        );
        assert_eq!(cache.hits.load(Ordering::Relaxed), 2);
        assert_eq!(cache.stale_hits.load(Ordering::Relaxed), 2);
    }

    /// Every component a restriction decision depends on is part of its cache key: the
    /// scope (plugin version and contents digest), the hook, and every field of the payload
    /// as delivered. The test walks every leaf of the delivered payloads the kernel's
    /// restriction hooks carry and changes it: a payload field that does not change the
    /// key fails here, so a new field can never be forgotten.
    #[test]
    fn f5_the_decision_key_covers_every_delivered_component() {
        use crate::hook_policy::{Data, Effect, HookClass};
        fn leaves(value: &Value, path: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
            match value {
                Value::Object(map) if !map.is_empty() => {
                    for (key, child) in map {
                        path.push(key.clone());
                        leaves(child, path, out);
                        path.pop();
                    }
                }
                Value::Array(items) if !items.is_empty() => {
                    for (index, child) in items.iter().enumerate() {
                        path.push(index.to_string());
                        leaves(child, path, out);
                        path.pop();
                    }
                }
                _ => out.push(path.clone()),
            }
        }
        fn changed(value: &Value, path: &[String]) -> Value {
            let mut copy = value.clone();
            let mut node = &mut copy;
            for step in path {
                node = match node {
                    Value::Array(items) => &mut items[step.parse::<usize>().expect("index")],
                    other => &mut other[step.as_str()],
                };
            }
            *node = json!({"changed": node.clone()});
            copy
        }
        let content = MachineName::new("content").expect("name");
        let principal = json!({"kind": "principal", "account": "u1", "roles": ["editor"], "admin": false, "permissions": ["content.view"]});
        let cases = [
            (
                "entity.content.access",
                Effect::Collect,
                json!({
                    "operation": "view", "entity_type": "content", "subtype": "article",
                    "entity": {"entity_type": "content", "id": "7", "revision_id": 3, "status": true, "owner_id": "u2", "title": "t"},
                    "account": "u1", "roles": ["editor"], "allowed": true, "context": principal,
                }),
            ),
            (
                "entity.content.restrict_query",
                Effect::Collect,
                json!({
                    "entity_type": "content", "subtype": null,
                    "query": {"subtypes": ["article"], "status": true, "conditions": [["title", "=", "x"]], "limit": 10, "offset": 20},
                    "context": principal,
                }),
            ),
            (
                "entity.content.validate",
                Effect::Collect,
                json!({
                    "entity_type": "content", "subtype": "article", "id": "7", "revision_id": 3,
                    "original": {"title": "a"}, "title": "b", "context": principal,
                }),
            ),
            (
                "entity.content.predelete",
                Effect::Veto,
                json!({
                    "entity_type": "content", "subtype": "article", "id": "7", "context": principal,
                }),
            ),
        ];
        let granted: BTreeSet<_> = [
            crate::Capability::EntityRead(content.clone()),
            crate::Capability::EntityWrite(content.clone()),
        ]
        .into_iter()
        .collect();
        for visitor in [false, true] {
            let mut granted = granted.clone();
            if visitor {
                granted.insert(crate::Capability::VisitorRead);
            }
            for (hook, effect, payload) in &cases {
                let class = HookClass::new(Data::Entity(content.clone()), *effect);
                let delivered = class.prepare_for(payload, &granted);
                let key = DecisionCache::key("t@1.0.0#c", hook, &delivered);
                assert_ne!(
                    key,
                    DecisionCache::key("t@1.0.1#c", hook, &delivered),
                    "version"
                );
                assert_ne!(
                    key,
                    DecisionCache::key("t@1.0.0#d", hook, &delivered),
                    "contents"
                );
                assert_ne!(
                    key,
                    DecisionCache::key("t@1.0.0#c", "entity.content.other", &delivered),
                    "hook"
                );
                // What a decision depends on reaches the plugin, so it is in the key.
                assert!(
                    delivered.get("entity_type").is_some(),
                    "{hook}: the entity type is not delivered"
                );
                let mut paths = Vec::new();
                leaves(&delivered, &mut Vec::new(), &mut paths);
                assert!(paths.len() >= 3, "{hook}: {delivered}");
                for path in paths {
                    let other = changed(&delivered, &path);
                    assert_ne!(
                        key,
                        DecisionCache::key("t@1.0.0#c", hook, &other),
                        "{hook}: changing `{}` of the delivered payload kept the key",
                        path.join(".")
                    );
                }
            }
        }
    }

    #[test]
    fn the_shared_epoch_forgets_and_refuses_older_decisions() {
        let site = SiteAdmission::new(Limits::default(), Arc::new(ManualClock::new()));
        let guard = site.guard(&MachineName::new("x").expect("name"));
        let key = DecisionCache::key("s", "h", &json!({}));
        guard
            .decisions
            .put(key, None, Ok(json!(1)), site.now(), site.epoch());
        assert!(!site.observe_epoch(0), "unchanged");
        assert!(
            guard
                .decisions
                .fresh(&key, site.now(), site.epoch())
                .is_some()
        );
        assert!(site.observe_epoch(5));
        assert_eq!(site.epoch(), 5);
        assert!(guard.decisions.fresh(&key, site.now(), 5).is_none());
    }

    #[test]
    fn compilations_per_signer_are_bounded() {
        let clock = Arc::new(ManualClock::new());
        let site = SiteAdmission::new(Limits::default(), clock.clone());
        for _ in 0..STAGING_COMPILES_PER_HOUR {
            site.charge_compile(Some("AA"))
                .expect("within the hour's allowance");
        }
        assert!(site.charge_compile(Some("aa")).is_err());
        assert!(site.charge_compile(None).is_ok(), "per signer");
        clock.advance(Duration::from_secs(3600));
        assert!(site.charge_compile(Some("aa")).is_ok(), "a new hour");
        assert!(site.stats(&MachineName::new("x").expect("name")).is_none());
        let guard = site.guard(&MachineName::new("x").expect("name"));
        assert!(!guard.suspended(clock.now()));
        assert_eq!(
            site.stats(&MachineName::new("x").expect("name"))
                .expect("stats"),
            AdmissionStats::default()
        );
    }
}
