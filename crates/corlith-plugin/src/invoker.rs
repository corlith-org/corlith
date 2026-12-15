//! How a running plugin is reached: the per-plugin [`Slot`] the hook bus calls through,
//! the [`Invoker`] that applies the delivery policy, admission control
//! ([`crate::admission`]) and failure semantics before entering the sandbox, and the
//! [`HoldStub`]s that answer a security-critical plugin's restriction hooks while it is
//! installed and meant to be enabled but not running.
//!
//! **Swapping versions.** Each plugin's hook registrations on the bus point at its slot,
//! never at a version. A slot holds at most one running version ([`ActivePlugin`]);
//! replacing it is one pointer swap under a lock, so every hook dispatch sees either the
//! old version or the new one, never neither and never both. The manager prepares a new
//! version completely (compiled, checked, probed, invoker built) before it swaps it in, so
//! the running version is never replaced by something that has not been proven to start.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use corlith_core::{Error, HookBus, HookHandler, MachineName, Result};
use serde_json::Value;

use crate::admission::{
    DecisionCache, Lane, Partition, PluginGuard, PrincipalClass, SiteAdmission,
};
use crate::bindings::corlith::plugin::types as wit;
use crate::capability::{Capability, HostName};
use crate::guard::is_fault;
use crate::hook_policy::{
    Classification, Data, Delivery, Effect, Failure, HookClass, HookPolicy, OnFailure,
    RestrictionHook, payload_entity_types,
};
use crate::host::{Host, LogLevel, OutboundRequest, OutboundResponse};
use crate::manifest::Manifest;
use crate::runtime::{CallContext, CompiledPlugin, Runtime};

/// The host a call that is not itself a cached decision goes through: a write to the
/// plugin's own key/value store forgets every decision cached for the plugin (they may
/// depend on what was written) and keeps decisions in flight from being cached.
struct ForgetsDecisionsOnWrite {
    inner: Arc<dyn Host>,
    guard: Arc<PluginGuard>,
}

#[async_trait]
impl Host for ForgetsDecisionsOnWrite {
    async fn log(&self, plugin: &MachineName, level: LogLevel, message: &str) {
        self.inner.log(plugin, level, message).await;
    }

    async fn kv_get(&self, plugin: &MachineName, key: &str) -> Result<Option<String>> {
        self.inner.kv_get(plugin, key).await
    }

    async fn kv_set(&self, plugin: &MachineName, key: &str, value: &str) -> Result<()> {
        let written = self.inner.kv_set(plugin, key, value).await;
        self.guard.decisions.clear(None);
        written
    }

    async fn kv_delete(&self, plugin: &MachineName, key: &str) -> Result<()> {
        let written = self.inner.kv_delete(plugin, key).await;
        self.guard.decisions.clear(None);
        written
    }

    async fn kv_list(
        &self,
        plugin: &MachineName,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.inner.kv_list(plugin, prefix, limit).await
    }

    async fn entity_get(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        id: &str,
    ) -> Result<Option<Value>> {
        self.inner.entity_get(plugin, entity_type, id).await
    }

    async fn entity_query(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        query: Value,
    ) -> Result<Value> {
        self.inner.entity_query(plugin, entity_type, query).await
    }

    async fn entity_save(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        entity: Value,
    ) -> Result<Value> {
        self.inner.entity_save(plugin, entity_type, entity).await
    }

    async fn entity_delete(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        id: &str,
    ) -> Result<()> {
        self.inner.entity_delete(plugin, entity_type, id).await
    }

    async fn config_get(&self, plugin: &MachineName, key: &str) -> Result<Option<Value>> {
        self.inner.config_get(plugin, key).await
    }

    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        self.inner.resolve(host).await
    }

    async fn http_fetch(
        &self,
        plugin: &MachineName,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.inner.http_fetch(plugin, request).await
    }
}

/// A plugin version that is loaded and may be called.
pub(crate) struct ActivePlugin {
    pub(crate) manifest: Manifest,
    pub(crate) invoker: Arc<Invoker>,
    /// SHA-256 of each asset of this version (empty when the record pins no package
    /// digest: such assets are not served).
    pub(crate) assets: BTreeMap<String, [u8; 32]>,
}

impl ActivePlugin {
    fn subscribes(&self, hook: &str, priority: i32) -> bool {
        self.manifest
            .hooks
            .iter()
            .any(|subscription| subscription.name == hook && subscription.priority == priority)
    }
}

/// Where a call runs and who pays for it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CallKind {
    lane: Lane,
    partition: Partition,
    /// A restriction decision this call makes is cached: its own key/value writes do not
    /// forget the plugin's cached decisions (every other call's do).
    decision: bool,
}

/// Every call into one loaded plugin version goes through here.
pub(crate) struct Invoker {
    pub(crate) runtime: Arc<Runtime>,
    /// The component; `None` for a theme package, which runs no code (it subscribes to no
    /// hook and declares no route, so nothing calls it).
    pub(crate) compiled: Option<CompiledPlugin>,
    pub(crate) context: CallContext,
    pub(crate) policy: Arc<HookPolicy>,
    pub(crate) site: Arc<SiteAdmission>,
    pub(crate) guard: Arc<PluginGuard>,
    /// How each subscribed hook was classified when this version started: what a
    /// delivery refused later ("denied") falls back to.
    pub(crate) classes: BTreeMap<String, HookClass>,
    /// What its cached decisions are scoped to: the plugin id, version and contents
    /// digest (part of every decision-cache key).
    pub(crate) scope: String,
    /// Set while this version is on probation (it replaced a running version).
    pub(crate) probation: OnceLock<Arc<Probation>>,
}

impl Invoker {
    fn granted(&self) -> &BTreeSet<Capability> {
        &self.context.granted
    }

    /// Deliver `hook` as the policy allows. A failed bus delivery (`direct == false`) is
    /// answered as its class's failure semantics say ([`crate::hook_policy::FAILURE_TABLE`]):
    /// the unchanged payload for `skip`/`ignore` classes, the error otherwise — unless a
    /// restriction-class decision for the same delivered payload is cached
    /// ([`crate::admission::DecisionCache`]). A direct call always gets the error.
    pub(crate) async fn hook(
        self: &Arc<Self>,
        hook: &str,
        payload: Value,
        direct: bool,
    ) -> Result<Value> {
        // Who the hook is fired for, as the kernel scoped it for this request (an explicit
        // class in the payload is kept): admission is partitioned by it. A class added
        // here is taken out of what goes back to the caller.
        let added = payload
            .as_object()
            .is_some_and(|map| !map.contains_key(PrincipalClass::KEY))
            && corlith_core::hooks::acting_class().is_some();
        let reply = self
            .attributed_hook(hook, corlith_core::hooks::attribute(payload), direct)
            .await;
        match reply {
            Ok(Value::Object(mut map)) if added => {
                map.remove(PrincipalClass::KEY);
                Ok(Value::Object(map))
            }
            other => other,
        }
    }

    async fn attributed_hook(
        self: &Arc<Self>,
        hook: &str,
        payload: Value,
        direct: bool,
    ) -> Result<Value> {
        let plugin = &self.context.plugin;
        let partition = PrincipalClass::of_payload(&payload).partition();
        match self.policy.delivery(plugin, hook, self.granted(), &payload) {
            Delivery::Skip(why) => {
                tracing::debug!(plugin = %plugin, hook, %why, "hook not delivered");
                if direct {
                    return Err(Error::access_denied(format!(
                        "hook `{hook}` is not delivered to plugin `{plugin}`: {why}"
                    )));
                }
                self.refused_delivery(hook, payload, &why)
            }
            Delivery::Observe(class) => {
                let delivered = class.prepare_for(&payload, self.granted());
                if direct {
                    let kind = CallKind {
                        lane: Lane::Decoration,
                        partition,
                        decision: false,
                    };
                    if let Err(error) = self.run_hook(hook, &delivered, None, kind).await {
                        tracing::warn!(plugin = %plugin, hook, %error, "read-only hook handler failed");
                    }
                } else {
                    self.in_background(hook, delivered, partition);
                }
                Ok(payload)
            }
            Delivery::Full(class) if class.effect == Effect::Notify && !direct => {
                self.in_background(hook, class.prepare_for(&payload, self.granted()), partition);
                Ok(payload)
            }
            Delivery::Full(class) => self.deliver(hook, payload, direct, class, partition).await,
        }
    }

    /// A delivery with the authority its class allows.
    async fn deliver(
        &self,
        hook: &str,
        payload: Value,
        direct: bool,
        class: HookClass,
        partition: Partition,
    ) -> Result<Value> {
        let plugin = &self.context.plugin;
        let delivered = class.prepare_for(&payload, self.granted());
        let lane = match class.effect {
            Effect::Collect | Effect::Veto | Effect::Alter => Lane::Critical(partition),
            Effect::Extend | Effect::Notify => Lane::Decoration,
        };
        // Restriction-class decisions are cached per version, hook and delivered payload
        // (bus deliveries), tagged with the shared epoch the call starts in.
        let cache = (!direct && class.is_restriction()).then(|| {
            let entity_type = match &class.data {
                Data::Entity(entity_type) => Some(entity_type.to_string()),
                _ => None,
            };
            (
                DecisionCache::key(&self.scope, hook, &delivered),
                entity_type,
            )
        });
        let decisions = &self.guard.decisions;
        let epoch = self.site.epoch();
        let generation = decisions.generation();
        if let Some((key, _)) = &cache
            && let Some(decided) = decisions.fresh(key, self.site.now(), epoch)
        {
            return Self::decided(&class, hook, &payload, &delivered, decided);
        }
        // A decision made while the epoch moved is not kept.
        let keep = |outcome: std::result::Result<Value, String>,
                    key: [u8; 32],
                    entity_type: Option<&str>| {
            if self.site.epoch() == epoch {
                decisions.put_since(
                    generation,
                    key,
                    entity_type,
                    outcome,
                    self.site.now(),
                    epoch,
                );
            }
        };
        match self
            .run_hook(
                hook,
                &delivered,
                None,
                CallKind {
                    lane,
                    partition,
                    decision: cache.is_some(),
                },
            )
            .await
        {
            Ok(reply) => {
                if let Some((key, entity_type)) = cache {
                    keep(Ok(reply.clone()), key, entity_type.as_deref());
                }
                class.accept_reply_for(hook, &payload, &delivered, reply)
            }
            Err(error) => {
                let failure = Failure::of(&error);
                if let Some((key, entity_type)) = &cache {
                    match (&failure, &error) {
                        // The plugin's own refusal is a decision.
                        (None, Error::Plugin(message)) => {
                            keep(Err(message.clone()), *key, entity_type.as_deref());
                        }
                        // A failed call is answered as the failure table says; a recent
                        // refusal may answer for it, a cached allow never does.
                        (Some(_), _) => {
                            if let Some(refusal) =
                                decisions.stale_refusal(key, self.site.now(), epoch)
                            {
                                tracing::warn!(plugin = %plugin, hook, %error, "delivery failed; answered with a recent cached refusal");
                                return Err(Error::plugin(refusal));
                            }
                        }
                        _ => {}
                    }
                }
                let outcome =
                    failure.map(|failure| class.failure_rule(hook, true).outcome(failure));
                match outcome {
                    Some(outcome) if !direct && !outcome.fails_closed() => {
                        tracing::warn!(plugin = %plugin, hook, %error, ?outcome, "hook delivery failed; skipped");
                        Ok(payload)
                    }
                    _ => Err(error),
                }
            }
        }
    }

    /// Answer from a cached decision.
    fn decided(
        class: &HookClass,
        hook: &str,
        payload: &Value,
        delivered: &Value,
        decided: std::result::Result<Value, String>,
    ) -> Result<Value> {
        match decided {
            Ok(reply) => class.accept_reply_for(hook, payload, delivered, reply),
            Err(message) => Err(Error::plugin(message)),
        }
    }

    /// A delivery the policy refuses at dispatch. A payload about another entity type is
    /// simply not addressed to this plugin; anything else (the classification or grant no
    /// longer allows it) is the failure `denied` of the class the plugin subscribed under.
    fn refused_delivery(&self, hook: &str, payload: Value, why: &str) -> Result<Value> {
        let plugin = &self.context.plugin;
        let addressed_elsewhere = match self.policy.classify(plugin, hook) {
            Classification::Class(class) => class
                .read_capability()
                .is_none_or(|needed| self.granted().contains(&needed)),
            _ => false,
        };
        if addressed_elsewhere {
            return Ok(payload);
        }
        let Some(class) = self.classes.get(hook) else {
            return Ok(payload);
        };
        let full = class
            .influence_capability()
            .is_none_or(|needed| self.granted().contains(&needed));
        if class
            .failure_rule(hook, full)
            .outcome(Failure::Denied)
            .fails_closed()
        {
            Err(Error::access_denied(format!(
                "hook `{hook}` can no longer be delivered to plugin `{plugin}` ({why}); \
                 failing closed"
            )))
        } else {
            Ok(payload)
        }
    }

    /// Run a delivery whose reply cannot change anything off the caller's path, in this
    /// plugin's own bounded background lane with its short deadline. Dropped (logged and
    /// counted for this plugin) when its lane or queue is full.
    fn in_background(self: &Arc<Self>, hook: &str, delivered: Value, partition: Partition) {
        let plugin = self.context.plugin.clone();
        let Ok(permit) = self.guard.background.clone().try_acquire_owned() else {
            self.guard
                .dropped_background
                .fetch_add(1, Ordering::Relaxed);
            tracing::warn!(plugin = %plugin, hook, "the plugin's background lane is full; delivery dropped");
            return;
        };
        let invoker = self.clone();
        let hook = hook.to_owned();
        let deadline = self
            .site
            .limits
            .background_timeout
            .min(self.site.limits.timeout);
        tokio::spawn(async move {
            let _permit = permit;
            let kind = CallKind {
                lane: Lane::Background,
                partition,
                decision: false,
            };
            if let Err(error) = invoker
                .run_hook(&hook, &delivered, Some(deadline), kind)
                .await
            {
                if matches!(Failure::of(&error), Some(Failure::Busy)) {
                    invoker
                        .guard
                        .dropped_background
                        .fetch_add(1, Ordering::Relaxed);
                }
                tracing::warn!(plugin = %plugin, hook, %error, "background hook delivery failed");
            }
        });
    }

    /// Admission (see [`crate::admission`]), the call itself, then accounting.
    async fn admitted<T, F, Fut>(
        &self,
        kind: CallKind,
        deadline: Option<Duration>,
        call: F,
    ) -> Result<T>
    where
        F: FnOnce(CallContext) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let plugin = self.context.plugin.as_str();
        let clock = &*self.site.clock;
        if let Some(probation) = self.probation.get()
            && probation.tripped.load(Ordering::SeqCst)
        {
            // Rolled back (or waiting for an administrator): this version answers no more
            // calls, and its restrictions fail closed meanwhile.
            return Err(Error::plugin(format!(
                "suspended: plugin `{plugin}` {} failed its probation",
                probation.version
            )));
        }
        let partition = self.guard.partition(kind.partition);
        if let Err(error) = partition.breaker.check(plugin, clock.now()) {
            self.guard.refused_suspended.fetch_add(1, Ordering::Relaxed);
            return Err(error);
        }
        let _own = partition.own.enter().await.inspect_err(|_| {
            self.guard.refused_busy.fetch_add(1, Ordering::Relaxed);
        })?;
        // After the plugin's own gate: queued calls cannot overshoot the budget.
        let mut ticket = partition.budget.reserve(plugin, clock).inspect_err(|_| {
            self.guard.refused_budget.fetch_add(1, Ordering::Relaxed);
        })?;
        let _lane = self.site.enter(kind.lane).await?;
        ticket.restart();
        let mut context = self.context.clone();
        if !kind.decision {
            // A plugin's decisions may depend on its own key/value store: a write from any
            // call that is not itself a cached decision forgets them (and keeps decisions
            // in flight from being cached).
            context.host = Arc::new(ForgetsDecisionsOnWrite {
                inner: context.host,
                guard: Arc::clone(&self.guard),
            });
        }
        if let Some(deadline) = deadline {
            context.limits.timeout = context.limits.timeout.min(deadline);
        }
        let result = call(context).await;
        drop(ticket);
        partition.breaker.record_fault(
            plugin,
            result.as_ref().err().is_some_and(is_fault),
            clock.now(),
        );
        if let Err(error) = &result
            && matches!(Failure::of(error), Some(Failure::Trap | Failure::Timeout))
            && let Some(probation) = self.probation.get()
            && probation.fault(clock.now())
        {
            self.fail_probation(probation);
            // Recorded (made permanent, or held) by the application at once, under its gate.
            self.site.probation_tripped.notify_one();
        }
        result
    }

    /// This version failed its probation: put the version it replaced back into the slot
    /// at once if it restricts at least as much (the manager makes that permanent and
    /// stages this version for review, [`crate::PluginManager::enforce_probation`]);
    /// otherwise this version keeps failing closed until an administrator decides.
    fn fail_probation(&self, probation: &Probation) {
        let plugin = &self.context.plugin;
        if let Some(previous) = &probation.previous
            && let Some(slot) = probation.slot.upgrade()
            && slot
                .current()
                .is_some_and(|current| std::ptr::eq(Arc::as_ptr(&current.invoker), self))
        {
            if let Some((provider, bus, registrations)) = probation
                .aside
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                let mut registered = slot
                    .registered
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                for (hook, priority, handler) in registrations {
                    bus.register(hook.clone(), provider.clone(), priority, handler.clone());
                    registered.push((hook, priority, handler));
                }
            }
            slot.swap(Some(previous.clone()));
            tracing::error!(plugin = %plugin, version = %probation.version, back_to = %probation.previous_version, "version failed its probation; rolled back");
        } else {
            tracing::error!(plugin = %plugin, version = %probation.version, "version failed its probation; the version it replaced restricts less, so it is not restored: failing closed until an administrator decides");
        }
    }
}

/// Registrations kept aside for a version that may be swapped back in: the provider, the
/// bus and the registrations.
type Aside = (String, Arc<HookBus>, Vec<Registration>);

/// A newly activated version's probation (see [`crate::Limits::probation`]).
pub(crate) struct Probation {
    /// The version on probation.
    pub(crate) version: semver::Version,
    /// The version it replaced.
    pub(crate) previous_version: semver::Version,
    /// The running version it replaced, if that one restricts at least as much: what a
    /// failed probation swaps back in.
    pub(crate) previous: Option<Arc<ActivePlugin>>,
    pub(crate) slot: Weak<Slot>,
    until: Instant,
    threshold: u32,
    pub(crate) faults: AtomicU32,
    /// Set once it failed: it answers no more calls.
    pub(crate) tripped: AtomicBool,
    /// The bus registrations only the replaced version had (provider, bus, registrations):
    /// registered again when it is swapped back in.
    aside: Mutex<Option<Aside>>,
}

impl Probation {
    pub(crate) fn new(
        version: semver::Version,
        previous_version: semver::Version,
        previous: Option<Arc<ActivePlugin>>,
        slot: Weak<Slot>,
        until: Instant,
        threshold: u32,
    ) -> Self {
        Self {
            version,
            previous_version,
            previous,
            slot,
            until,
            threshold: threshold.max(1),
            faults: AtomicU32::new(0),
            tripped: AtomicBool::new(false),
            aside: Mutex::new(None),
        }
    }

    /// Count one trap or timeout at `now`; whether this one failed the probation.
    fn fault(&self, now: Instant) -> bool {
        if now >= self.until || self.tripped.load(Ordering::SeqCst) {
            return false;
        }
        let faults = self.faults.fetch_add(1, Ordering::SeqCst) + 1;
        faults >= self.threshold && !self.tripped.swap(true, Ordering::SeqCst)
    }

    /// Remember the registrations only the replaced version had.
    pub(crate) fn keep_aside(
        &self,
        provider: String,
        bus: Arc<HookBus>,
        registrations: Vec<Registration>,
    ) {
        *self.aside.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((provider, bus, registrations));
    }

    pub(crate) fn tripped(&self) -> bool {
        self.tripped.load(Ordering::SeqCst)
    }

    /// Whether it still matters at `now`: failed (not yet enforced), or still in its window.
    pub(crate) fn is_pending(&self, now: Instant) -> bool {
        self.tripped() || now < self.until
    }
}

impl Invoker {
    async fn run_hook(
        &self,
        hook: &str,
        payload: &Value,
        deadline: Option<Duration>,
        kind: CallKind,
    ) -> Result<Value> {
        let compiled = self.code()?;
        self.admitted(kind, deadline, |context| {
            self.runtime.call_hook(compiled, context, hook, payload)
        })
        .await
    }

    /// A request to one of the plugin's routes, made for a principal of `class`.
    pub(crate) async fn request(
        &self,
        request: wit::Request,
        class: PrincipalClass,
    ) -> Result<wit::Response> {
        let kind = CallKind {
            lane: Lane::Decoration,
            partition: class.partition(),
            decision: false,
        };
        let compiled = self.code()?;
        self.admitted(kind, None, |context| {
            self.runtime.call_request(compiled, context, request)
        })
        .await
    }

    /// The component to call; a theme package has none.
    fn code(&self) -> Result<&CompiledPlugin> {
        self.compiled
            .as_ref()
            .ok_or_else(|| Error::plugin("a theme package runs no code"))
    }
}

/// One bus registration made for a slot: `(hook, priority, handler)`.
pub(crate) type Registration = (String, i32, Arc<dyn HookHandler>);

/// One plugin's place on the hook bus: whatever version is in it answers.
#[derive(Default)]
pub(crate) struct Slot {
    current: RwLock<Option<Arc<ActivePlugin>>>,
    /// The bus registrations made for this slot: `(hook, priority, handler)`.
    pub(crate) registered: Mutex<Vec<Registration>>,
}

impl Slot {
    pub(crate) fn current(&self) -> Option<Arc<ActivePlugin>> {
        self.current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Swap the running version (the single atomic step of a version change); returns
    /// the one it replaced.
    pub(crate) fn swap(&self, next: Option<Arc<ActivePlugin>>) -> Option<Arc<ActivePlugin>> {
        std::mem::replace(
            &mut *self.current.write().unwrap_or_else(PoisonError::into_inner),
            next,
        )
    }
}

/// Calls the slot's running version from the hook bus; passes the payload on unchanged
/// when the slot is empty or its version does not subscribe to this hook at this priority.
pub(crate) struct SlotHook {
    pub(crate) slot: Weak<Slot>,
    pub(crate) hook: String,
    pub(crate) priority: i32,
}

#[async_trait]
impl HookHandler for SlotHook {
    async fn call(&self, hook: &str, payload: Value) -> Result<Value> {
        let active = self.slot.upgrade().and_then(|slot| slot.current());
        match active {
            Some(active) if hook == self.hook && active.subscribes(hook, self.priority) => {
                active.invoker.hook(hook, payload, false).await
            }
            _ => Ok(payload),
        }
    }
}

/// The bus provider under which a held plugin's denying stubs are registered. Kept apart
/// from the plugin's own provider (`plugin:<id>`), so nothing that removes a stopped
/// plugin's registrations (a reload elsewhere, a failed start) removes its stubs.
pub(crate) fn hold_provider(id: &MachineName) -> String {
    format!("plugin-hold:{id}")
}

/// Answers one restriction hook of a security-critical plugin that is installed and meant
/// to be enabled but not running: `deny`/`veto` (the failure `suspended`), exactly as a
/// failed delivery of that hook would be answered, so absence is never more permissive
/// than failure. A payload about another entity type passes, as it would for the running
/// plugin (it is not addressed to it).
pub(crate) struct HoldStub {
    pub(crate) plugin: MachineName,
    pub(crate) restriction: RestrictionHook,
    pub(crate) reason: String,
}

#[async_trait]
impl HookHandler for HoldStub {
    async fn call(&self, hook: &str, payload: Value) -> Result<Value> {
        if hook != self.restriction.hook {
            return Ok(payload);
        }
        if let Some(entity_type) = &self.restriction.entity_type
            && payload_entity_types(&payload)
                .into_iter()
                .any(|named| named != entity_type.as_str())
        {
            return Ok(payload);
        }
        let outcome = match self.restriction.on_failure {
            OnFailure::Deny => "denied",
            _ => "vetoed",
        };
        Err(Error::plugin(format!(
            "suspended: plugin `{}` is installed and meant to be enabled but is not running \
             ({}); its `{hook}` restriction is {outcome} until an administrator enables, \
             disables or uninstalls it",
            self.plugin, self.reason
        )))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::admission::SystemClock;
    use crate::limits::Limits;
    use crate::testing::MemoryHost;

    /// Every host call passes through unchanged; only key/value writes forget the plugin's
    /// cached decisions.
    #[tokio::test]
    async fn key_value_writes_forget_cached_decisions_and_nothing_else_does() {
        let site = SiteAdmission::new(Limits::default(), Arc::new(SystemClock));
        let plugin = MachineName::new("p").expect("id");
        let guard = site.guard(&plugin);
        let inner = Arc::new(MemoryHost::new());
        let host = ForgetsDecisionsOnWrite {
            inner: inner.clone(),
            guard: guard.clone(),
        };
        let content = MachineName::new("content").expect("type");
        let generation = guard.decisions.generation();
        host.log(&plugin, LogLevel::Info, "hello").await;
        assert_eq!(host.kv_get(&plugin, "k").await.expect("reads"), None);
        assert!(
            host.kv_list(&plugin, "", 10)
                .await
                .expect("lists")
                .is_empty()
        );
        assert!(
            host.config_get(&plugin, "x")
                .await
                .expect("reads")
                .is_none()
        );
        let _ = host.entity_get(&plugin, &content, "1").await;
        let _ = host.entity_query(&plugin, &content, json!({})).await;
        let _ = host.entity_save(&plugin, &content, json!({})).await;
        let _ = host.entity_delete(&plugin, &content, "1").await;
        let example = HostName::new("example.com").expect("host");
        assert!(host.resolve(&example).await.is_err(), "not in the test DNS");
        let _ = host
            .http_fetch(
                &plugin,
                OutboundRequest {
                    method: "GET".into(),
                    url: "https://example.com/".into(),
                    host: example,
                    addresses: Vec::new(),
                    headers: Vec::new(),
                    body: Vec::new(),
                    max_response_bytes: 1,
                    timeout: Duration::from_millis(1),
                    allow_http: false,
                },
            )
            .await;
        assert_eq!(
            guard.decisions.generation(),
            generation,
            "reads forget nothing"
        );
        host.kv_set(&plugin, "k", "v").await.expect("writes");
        assert_eq!(guard.decisions.generation(), generation + 1);
        host.kv_delete(&plugin, "k").await.expect("deletes");
        assert_eq!(guard.decisions.generation(), generation + 2);
        assert_eq!(inner.kv_get(&plugin, "k").await.expect("reads"), None);
    }
}
