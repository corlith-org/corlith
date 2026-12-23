//! The hook bus: the one extension mechanism shared by native modules and sandboxed plugins.
//!
//! A hook is a named extension point carrying a JSON payload. JSON is deliberate: it is the
//! only representation that crosses the WebAssembly boundary unchanged, so a plugin and a
//! compiled-in module subscribe to exactly the same thing.
//!
//! Two invocation styles exist:
//!
//! * [`HookBus::filter`] threads a value through every handler in priority order, each
//!   returning the (possibly altered) value — an "alter" chain.
//! * [`HookBus::dispatch`] notifies every handler of an event and collects their results.
//!
//! Both are fault-isolating: a failing handler is logged and skipped so one broken
//! extension cannot take the site down. Use [`HookBus::try_filter`] where a handler must be
//! able to veto (for example validation).
//!
//! # Ownership
//!
//! Handlers may capture the services they need, and those services usually reach this bus
//! again (an entity service fires hooks), so a registered handler and the bus keep each
//! other alive. The bus's owner breaks that cycle structurally: it calls
//! [`HookBus::close`] when the application it belongs to is dropped, which drops every
//! handler and refuses new registrations. A closed bus fails closed for whatever needs a
//! handler's answer: [`try_filter`], [`idle`], [`dispatch_checked`], [`filter_checked`] and
//! [`registrations_matching`] return an error, so nothing that needs a handler's approval goes
//! through, and no decision reads "no handler" as "nothing objects", once its handlers are
//! gone. What only notifies ([`dispatch`], [`filter`]) reaches no one on a closed bus: its
//! notification is lost (the entity service logs each one it loses). [`providers`] is for
//! showing and testing what is registered, never for deciding.
//!
//! [`try_filter`]: HookBus::try_filter
//! [`idle`]: HookBus::idle
//! [`dispatch_checked`]: HookBus::dispatch_checked
//! [`filter_checked`]: HookBus::filter_checked
//! [`registrations_matching`]: HookBus::registrations_matching
//! [`providers`]: HookBus::providers
//! [`dispatch`]: HookBus::dispatch
//! [`filter`]: HookBus::filter

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use serde_json::Value;

use crate::Result;

/// Something that can handle a hook invocation.
#[async_trait]
pub trait HookHandler: Send + Sync {
    /// Handle `hook` with `payload`. For filters the return value replaces the payload; for
    /// dispatched events it is reported back to the caller.
    async fn call(&self, hook: &str, payload: Value) -> Result<Value>;
}

struct FnHandler<F>(F);

#[async_trait]
impl<F, Fut> HookHandler for FnHandler<F>
where
    F: Fn(Value) -> Fut + Send + Sync,
    Fut: Future<Output = Result<Value>> + Send,
{
    async fn call(&self, _hook: &str, payload: Value) -> Result<Value> {
        (self.0)(payload).await
    }
}

/// Wrap an async closure as a [`HookHandler`].
pub fn handler_fn<F, Fut>(f: F) -> Arc<dyn HookHandler>
where
    F: Fn(Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value>> + Send + 'static,
{
    Arc::new(FnHandler(f))
}

#[derive(Clone)]
struct Registration {
    provider: String,
    priority: i32,
    handler: Arc<dyn HookHandler>,
}

/// The outcome of one handler during [`HookBus::dispatch`].
#[derive(Debug)]
pub struct HookOutcome {
    /// The module or plugin whose handler ran.
    pub provider: String,
    pub result: Result<Value>,
}

/// Registry and dispatcher for hooks.
#[derive(Default)]
pub struct HookBus {
    hooks: RwLock<HashMap<String, Vec<Registration>>>,
    closed: AtomicBool,
    lost: AtomicU64,
}

/// What [`HookBus::try_filter`] reports on a closed bus.
pub const BUS_CLOSED: &str = "hooks are no longer available (the application has stopped)";

impl std::fmt::Debug for HookBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hooks = self.hooks.read().unwrap_or_else(PoisonError::into_inner);
        let mut map = f.debug_map();
        for (hook, registrations) in hooks.iter() {
            let providers: Vec<&str> = registrations.iter().map(|r| r.provider.as_str()).collect();
            map.entry(hook, &providers);
        }
        map.finish()
    }
}

impl HookBus {
    /// Default handler priority. Lower runs first.
    pub const DEFAULT_PRIORITY: i32 = 0;

    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe `handler` to `hook` on behalf of `provider`.
    ///
    /// Handlers run in ascending `priority`; ties run in registration order.
    pub fn register(
        &self,
        hook: impl Into<String>,
        provider: impl Into<String>,
        priority: i32,
        handler: Arc<dyn HookHandler>,
    ) {
        let mut hooks = self.hooks.write().unwrap_or_else(PoisonError::into_inner);
        // Checked under the lock, so a registration racing `close` is never kept.
        if self.is_closed() {
            tracing::debug!("hook registration after the bus was closed; ignored");
            return;
        }
        let registrations = hooks.entry(hook.into()).or_default();
        registrations.push(Registration {
            provider: provider.into(),
            priority,
            handler,
        });
        // Stable sort keeps registration order among equal priorities.
        registrations.sort_by_key(|registration| registration.priority);
    }

    /// Drop every handler and refuse new ones (see the module docs). Idempotent.
    pub fn close(&self) {
        let mut hooks = self.hooks.write().unwrap_or_else(PoisonError::into_inner);
        self.closed.store(true, Ordering::SeqCst);
        // Dropped after the lock is released: a handler's drop may touch the bus.
        let dropped = std::mem::take(&mut *hooks);
        drop(hooks);
        drop(dropped);
    }

    /// Whether [`close`](Self::close) was called.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Count a notification of a change that this bus did not (or may not) deliver: whoever
    /// notifies logs it and counts it here.
    pub fn note_lost(&self) {
        self.lost.fetch_add(1, Ordering::SeqCst);
    }

    /// How many notifications were counted as lost ([`note_lost`](Self::note_lost)).
    pub fn lost(&self) -> u64 {
        self.lost.load(Ordering::SeqCst)
    }

    /// Number of registrations on every hook.
    pub fn len(&self) -> usize {
        self.hooks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(Vec::len)
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Remove every handler registered by `provider` (used when a plugin is disabled).
    pub fn remove_provider(&self, provider: &str) {
        let mut hooks = self.hooks.write().unwrap_or_else(PoisonError::into_inner);
        hooks.retain(|_, registrations| {
            registrations.retain(|registration| registration.provider != provider);
            !registrations.is_empty()
        });
    }

    /// Every handler `provider` has registered, on any hook (to be removed later with
    /// [`remove_handlers`](Self::remove_handlers)).
    pub fn handlers_of(&self, provider: &str) -> Vec<Arc<dyn HookHandler>> {
        let hooks = self.hooks.read().unwrap_or_else(PoisonError::into_inner);
        hooks
            .values()
            .flatten()
            .filter(|registration| registration.provider == provider)
            .map(|registration| Arc::clone(&registration.handler))
            .collect()
    }

    /// Atomically remove exactly these registrations of `provider` (matched by handler
    /// identity), keeping any it registered since. Lets a provider's replacement handlers
    /// be registered *before* the old ones go, so its hooks are never absent.
    pub fn remove_handlers(&self, provider: &str, handlers: &[Arc<dyn HookHandler>]) {
        let same = |a: &Arc<dyn HookHandler>, b: &Arc<dyn HookHandler>| {
            std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b))
        };
        let mut hooks = self.hooks.write().unwrap_or_else(PoisonError::into_inner);
        hooks.retain(|_, registrations| {
            registrations.retain(|registration| {
                registration.provider != provider
                    || !handlers.iter().any(|old| same(old, &registration.handler))
            });
            !registrations.is_empty()
        });
    }

    /// Whether nothing is subscribed to any of `hooks`, for skipping work when no handler
    /// would run. Fails on a closed bus: there "nothing subscribed" means "the handlers are
    /// gone", and a security-relevant caller must not read that as "nothing objects".
    pub fn idle<'a>(&self, hooks: impl IntoIterator<Item = &'a str>) -> Result<bool> {
        let mut idle = true;
        for hook in hooks {
            idle &= self.checked_snapshot(hook)?.is_empty();
        }
        // Asked of no hook at all: a closed bus still answers no "nothing there".
        self.open(idle)
    }

    /// Every `(hook, provider)` registration whose hook name `matches`, in no particular order
    /// (for rules over families of hooks, such as every scope of an entity read hook). Fails on
    /// a closed bus, read after the copy as [`idle`](Self::idle) reads it: an empty list there
    /// is no "nobody is subscribed" (forty-seventh review AN1).
    pub fn registrations_matching(
        &self,
        matches: impl Fn(&str) -> bool,
    ) -> Result<Vec<(String, String)>> {
        let hooks = self.hooks.read().unwrap_or_else(PoisonError::into_inner);
        let found = hooks
            .iter()
            .filter(|(hook, _)| matches(hook))
            .flat_map(|(hook, registrations)| {
                registrations
                    .iter()
                    .map(|registration| (hook.clone(), registration.provider.clone()))
            })
            .collect();
        drop(hooks);
        self.open(found)
    }

    /// Providers subscribed to `hook`, in execution order: for showing and testing what is
    /// registered. An empty answer decides nothing (a closed bus gives one too): whoever decides
    /// asks [`idle`](Self::idle) or dispatches checked.
    pub fn providers(&self, hook: &str) -> Vec<String> {
        self.snapshot(hook)
            .into_iter()
            .map(|registration| registration.provider)
            .collect()
    }

    /// Thread `value` through every handler. A failing handler is logged and skipped,
    /// leaving the value as it was before that handler ran.
    pub async fn filter(&self, hook: &str, value: Value) -> Value {
        Self::thread(hook, self.snapshot(hook), value).await
    }

    /// [`filter`](Self::filter) for a caller whose answer is wrong without its handlers: a
    /// failing handler is still skipped, but a closed bus is an error (forty-seventh review AN1).
    pub async fn filter_checked(&self, hook: &str, value: Value) -> Result<Value> {
        Ok(Self::thread(hook, self.checked_snapshot(hook)?, value).await)
    }

    /// Thread `value` through `registrations`, a failing one skipped.
    async fn thread(hook: &str, registrations: Vec<Registration>, mut value: Value) -> Value {
        for registration in registrations {
            match registration.handler.call(hook, value.clone()).await {
                Ok(next) => value = next,
                Err(error) => log_failure(hook, &registration.provider, &error),
            }
        }
        value
    }

    /// Like [`filter`](Self::filter) but the first failing handler aborts the chain. On a
    /// closed bus it fails (see the module docs).
    pub async fn try_filter(&self, hook: &str, mut value: Value) -> Result<Value> {
        for registration in self.checked_snapshot(hook)? {
            value = registration.handler.call(hook, value).await?;
        }
        Ok(value)
    }

    /// Notify every handler of an event. All handlers run even if some fail. On a closed bus
    /// it reaches no one and answers no outcome: a caller that decides on the replies uses
    /// [`dispatch_checked`](Self::dispatch_checked).
    pub async fn dispatch(&self, hook: &str, payload: &Value) -> Vec<HookOutcome> {
        let registrations = self.snapshot(hook);
        Self::run_all(hook, registrations, payload).await
    }

    /// [`dispatch`](Self::dispatch) for a caller that decides on the replies (an access
    /// decision, field access, a file scan): it fails on a closed bus, checked **after** the
    /// registrations were copied (forty-fourth review AK1). [`close`](Self::close) sets the flag
    /// and drops the handlers under one write lock, so a copy taken after the close is empty and
    /// sees the flag: "no reply" is never a closed bus read as "nothing objects", whenever the
    /// bus closes — before the caller looked, or between two of its dispatches.
    pub async fn dispatch_checked(&self, hook: &str, payload: &Value) -> Result<Vec<HookOutcome>> {
        let registrations = self.checked_snapshot(hook)?;
        Ok(Self::run_all(hook, registrations, payload).await)
    }

    /// The one way a caller that needs a handler's answer reads the registrations of `hook`
    /// ([`try_filter`](Self::try_filter), [`idle`](Self::idle),
    /// [`dispatch_checked`](Self::dispatch_checked), [`filter_checked`](Self::filter_checked)):
    /// copied first, the flag read after, so a copy is never an empty list taken from a closed
    /// bus (forty-fifth review AL9).
    fn checked_snapshot(&self, hook: &str) -> Result<Vec<Registration>> {
        self.open(self.snapshot(hook))
    }

    /// `copied` (read from the registrations before this is called), unless the bus is closed.
    fn open<T>(&self, copied: T) -> Result<T> {
        if self.is_closed() {
            return Err(crate::Error::internal(BUS_CLOSED));
        }
        Ok(copied)
    }

    /// Call each of `registrations` with `payload`, logging failures.
    async fn run_all(
        hook: &str,
        registrations: Vec<Registration>,
        payload: &Value,
    ) -> Vec<HookOutcome> {
        let mut outcomes = Vec::new();
        for registration in registrations {
            let result = registration.handler.call(hook, payload.clone()).await;
            if let Err(error) = &result {
                log_failure(hook, &registration.provider, error);
            }
            outcomes.push(HookOutcome {
                provider: registration.provider,
                result,
            });
        }
        outcomes
    }

    /// Copy the registrations out so no lock is held across an `.await`.
    fn snapshot(&self, hook: &str) -> Vec<Registration> {
        let hooks = self.hooks.read().unwrap_or_else(PoisonError::into_inner);
        hooks.get(hook).cloned().unwrap_or_default()
    }
}

fn log_failure(hook: &str, provider: &str, error: &crate::Error) {
    tracing::warn!(hook, provider, %error, "hook handler failed");
}

/// The payload key naming the class of principal a hook is fired for: `"anonymous"`,
/// `"authenticated"`, `"administrator"` or `"system"` (the plugin crate's admission
/// control partitions a plugin's budget, gate and breaker by it).
pub const PRINCIPAL_CLASS_KEY: &str = "principal_class";

tokio::task_local! {
    /// The principal class of the work running on this task, filled in once the request's
    /// principal is resolved (see [`acting`]).
    static ACTING: Arc<std::sync::OnceLock<&'static str>>;
}

/// Run `work` with a principal-class slot that the first [`set_acting_class`] on this
/// task fills (the kernel wraps every request in one and fills it where it resolves the
/// request's principal). Hooks fired inside `work` are attributed to that class by
/// [`attribute`]. A nested scope starts empty.
pub async fn acting<F: Future>(work: F) -> F::Output {
    ACTING
        .scope(Arc::new(std::sync::OnceLock::new()), work)
        .await
}

/// Run `work` attributed to `class` (for example `"system"` for work the command line or
/// a background job does on nobody's behalf).
pub async fn acting_as<F: Future>(class: &'static str, work: F) -> F::Output {
    let slot = std::sync::OnceLock::new();
    let _ = slot.set(class);
    ACTING.scope(Arc::new(slot), work).await
}

/// Record the principal class of the current [`acting`] scope. The first value set wins
/// (a request has one principal); outside a scope this does nothing.
pub fn set_acting_class(class: &'static str) {
    let _ = ACTING.try_with(|slot| slot.set(class));
}

/// The principal class of the current task, if a scope set one.
pub fn acting_class() -> Option<&'static str> {
    ACTING.try_with(|slot| slot.get().copied()).ok().flatten()
}

/// `payload` with [`PRINCIPAL_CLASS_KEY`] set to the current [`acting_class`], unless the
/// payload is not an object, already names a class, or no class is known.
pub fn attribute(payload: Value) -> Value {
    match (payload, acting_class()) {
        (Value::Object(mut map), Some(class)) if !map.contains_key(PRINCIPAL_CLASS_KEY) => {
            map.insert(PRINCIPAL_CLASS_KEY.to_owned(), Value::from(class));
            Value::Object(map)
        }
        (payload, _) => payload,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Error;

    fn append(suffix: &'static str) -> Arc<dyn HookHandler> {
        handler_fn(move |value: Value| async move {
            Ok(json!(format!(
                "{}{suffix}",
                value.as_str().unwrap_or_default()
            )))
        })
    }

    fn failing() -> Arc<dyn HookHandler> {
        handler_fn(|_| async { Err(Error::plugin("trap")) })
    }

    #[tokio::test]
    async fn filter_runs_in_priority_then_registration_order() {
        let bus = HookBus::new();
        bus.register("title", "late", 10, append("c"));
        bus.register("title", "first", -5, append("a"));
        bus.register("title", "default", HookBus::DEFAULT_PRIORITY, append("b"));
        bus.register("title", "late2", 10, append("d"));
        assert_eq!(
            bus.providers("title"),
            ["first", "default", "late", "late2"]
        );
        assert_eq!(bus.filter("title", json!("")).await, json!("abcd"));
    }

    #[tokio::test]
    async fn filter_skips_failures_but_try_filter_aborts() {
        let bus = HookBus::new();
        bus.register("title", "one", 0, append("a"));
        bus.register("title", "broken", 1, failing());
        bus.register("title", "two", 2, append("b"));
        assert_eq!(bus.filter("title", json!("")).await, json!("ab"));
        assert!(matches!(
            bus.try_filter("title", json!("")).await,
            Err(Error::Plugin(_))
        ));
    }

    #[tokio::test]
    async fn try_filter_succeeds_when_all_handlers_do() {
        let bus = HookBus::new();
        bus.register("title", "one", 0, append("a"));
        assert_eq!(
            bus.try_filter("title", json!("x")).await.expect("ok"),
            json!("xa")
        );
    }

    #[tokio::test]
    async fn dispatch_runs_everything_and_reports_outcomes() {
        let bus = HookBus::new();
        bus.register("saved", "broken", 0, failing());
        bus.register("saved", "ok", 1, append("!"));
        let outcomes = bus.dispatch("saved", &json!("hi")).await;
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0].provider, "broken");
        assert!(outcomes[0].result.is_err());
        assert_eq!(outcomes[1].result.as_ref().expect("ok"), &json!("hi!"));
    }

    #[tokio::test]
    async fn unknown_hooks_are_noops_and_providers_can_be_removed() {
        let bus = HookBus::new();
        assert_eq!(bus.filter("nothing", json!(1)).await, json!(1));
        assert!(bus.dispatch("nothing", &json!(1)).await.is_empty());

        bus.register("a", "plugin_x", 0, append("x"));
        bus.register("b", "plugin_x", 0, append("x"));
        bus.register("b", "core", 0, append("c"));
        assert!(format!("{bus:?}").contains("plugin_x"));
        bus.remove_provider("plugin_x");
        assert!(bus.providers("a").is_empty());
        assert_eq!(bus.providers("b"), ["core"]);
    }

    #[tokio::test]
    async fn closing_drops_handlers_refuses_registrations_and_fails_closed() {
        struct Flag(Arc<AtomicBool>);
        impl Drop for Flag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let bus = Arc::new(HookBus::new());
        let flag = Flag(Arc::clone(&dropped));
        // The handler keeps the bus alive: the cycle `close` exists to break.
        let captured = Arc::clone(&bus);
        bus.register(
            "a",
            "m",
            0,
            handler_fn(move |value: Value| {
                let _keep = (&flag, &captured);
                async move { Ok(value) }
            }),
        );
        assert_eq!(bus.len(), 1);
        assert!(bus.try_filter("a", json!(1)).await.is_ok());
        let weak = Arc::downgrade(&bus);
        bus.close();
        assert!(bus.is_closed() && bus.is_empty());
        assert!(dropped.load(Ordering::SeqCst), "the handler was dropped");
        bus.register("a", "m", 0, append("x"));
        assert!(bus.is_empty(), "registrations after close are refused");
        assert!(matches!(
            bus.try_filter("a", json!(1)).await,
            Err(Error::Internal(m)) if m == BUS_CLOSED
        ));
        assert_eq!(bus.filter("a", json!(1)).await, json!(1));
        drop(bus);
        assert!(weak.upgrade().is_none(), "nothing keeps the bus alive");
    }

    /// Forty-fourth review AK1 (exploit): a caller deciding on replies over several hooks saw
    /// handlers, then the bus closed while the first one ran; the later hooks dispatched to no
    /// one and "no reply" read as "nothing objects". `dispatch_checked` fails once the bus is
    /// closed, checked after its copy of the registrations; the other direction: on an open bus
    /// it answers what `dispatch` answers, a hook without handlers included.
    #[tokio::test]
    async fn a_checked_dispatch_fails_once_the_bus_closes_between_dispatches() {
        let bus = Arc::new(HookBus::new());
        let closing = Arc::downgrade(&bus);
        bus.register(
            "first",
            "m",
            0,
            handler_fn(move |value: Value| {
                let closing = closing.clone();
                async move {
                    if let Some(bus) = closing.upgrade() {
                        bus.close();
                    }
                    Ok(value)
                }
            }),
        );
        bus.register("second", "m", 0, append("x"));
        assert!(
            bus.dispatch_checked("nothing", &json!(1))
                .await
                .expect("open")
                .is_empty(),
            "an open bus with no handler answers no outcome"
        );
        let first = bus.dispatch_checked("first", &json!("a")).await;
        assert_eq!(first.expect("open when copied").len(), 1);
        assert!(bus.is_closed(), "the first handler closed it");
        assert!(matches!(
            bus.dispatch_checked("second", &json!("a")).await,
            Err(Error::Internal(m)) if m == BUS_CLOSED
        ));
        assert!(
            bus.dispatch("second", &json!("a")).await.is_empty(),
            "the unchecked dispatch reaches no one"
        );
        // Forty-fifth review AL9: the filter and the "anyone there?" question take the same
        // copy-then-check path.
        assert!(matches!(
            bus.try_filter("second", json!("a")).await,
            Err(Error::Internal(m)) if m == BUS_CLOSED
        ));
        assert!(bus.idle(["nothing", "second"]).is_err());
        assert!(bus.idle([]).is_err(), "asked of no hook, still no answer");
    }

    /// Forty-seventh review AN1: every way to ask who is subscribed, or to have an answer
    /// completed by handlers, fails on a closed bus; the other direction: open, each answers.
    #[tokio::test]
    async fn no_checked_reading_answers_on_a_closed_bus() {
        let bus = HookBus::new();
        bus.register("page.props", "m", 0, append("x"));
        bus.register("page.props", "broken", 1, failing());
        let matching = |name: &str| name.starts_with("page.");
        assert_eq!(bus.registrations_matching(matching).expect("open").len(), 2);
        assert_eq!(
            bus.filter_checked("page.props", json!("a"))
                .await
                .expect("open, a failing handler skipped"),
            json!("ax")
        );
        bus.close();
        assert!(matches!(
            bus.registrations_matching(matching),
            Err(Error::Internal(m)) if m == BUS_CLOSED
        ));
        assert!(matches!(
            bus.filter_checked("page.props", json!("a")).await,
            Err(Error::Internal(m)) if m == BUS_CLOSED
        ));
    }

    #[tokio::test]
    async fn replacement_handlers_are_registered_before_the_old_ones_go() {
        let bus = HookBus::new();
        bus.register("a", "plugin_x", 0, append("1"));
        bus.register("b", "plugin_x", 0, append("1"));
        bus.register("a", "core", 0, append("c"));
        let old = bus.handlers_of("plugin_x");
        assert_eq!(old.len(), 2);
        // The replacement goes in first: never absent, briefly doubled.
        bus.register("a", "plugin_x", 0, append("2"));
        bus.remove_handlers("plugin_x", &old);
        assert_eq!(bus.providers("a"), ["core", "plugin_x"]);
        assert!(bus.providers("b").is_empty());
        assert_eq!(bus.filter("a", json!("")).await, json!("c2"));
        // Removing handlers another provider registered does nothing.
        bus.remove_handlers("core", &bus.handlers_of("plugin_x"));
        assert_eq!(bus.providers("a"), ["core", "plugin_x"]);
    }

    #[tokio::test]
    async fn payloads_are_attributed_to_the_acting_class() {
        let payload = json!({"entities": []});
        assert_eq!(attribute(payload.clone()), payload, "no scope, no class");
        acting(async {
            assert_eq!(attribute(payload.clone()), payload, "not resolved yet");
            set_acting_class("anonymous");
            set_acting_class("administrator");
            assert_eq!(acting_class(), Some("anonymous"), "the first class wins");
            assert_eq!(
                attribute(payload.clone())[PRINCIPAL_CLASS_KEY],
                json!("anonymous")
            );
            // An explicit class is kept, and non-objects are left alone.
            let explicit = json!({ PRINCIPAL_CLASS_KEY: "system" });
            assert_eq!(attribute(explicit.clone()), explicit);
            assert_eq!(attribute(json!([1])), json!([1]));
            acting(async { assert_eq!(acting_class(), None, "a nested scope starts empty") }).await;
        })
        .await;
        acting_as("system", async {
            assert_eq!(acting_class(), Some("system"));
        })
        .await;
        set_acting_class("administrator");
        assert_eq!(acting_class(), None, "outside a scope nothing is recorded");
    }
}
