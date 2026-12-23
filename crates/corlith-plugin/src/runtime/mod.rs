//! The wasmtime sandbox.
//!
//! * One [`Runtime`] (one `Engine`) per process; components are compiled once per distinct
//!   wasm digest and pre-linked (`InstancePre`), so unsupported imports fail at load.
//! * Every call gets a fresh `Store` and instance: no state survives between calls or
//!   leaks between plugins. Per call: fuel, a memory/table/instance limiter, an epoch
//!   deadline (wasm yields to the executor every tick and is interrupted at the deadline)
//!   and a `tokio` timeout over the whole call, which also bounds time spent awaiting host
//!   imports.
//! * WASI is linked but locked down: no preopened directories, environment, arguments,
//!   stdin, network or name lookup; stdout/stderr are discarded; clocks are coarsened
//!   ([`clock`]); host-side resources are capped per call.
//! * Every supported interface version has its own world ([`crate::bindings`]); a
//!   component is matched to exactly one at compile time and called through it.
//! * Compiled code may be cached on disk ([`Runtime::with_compile_cache`]); only entries a
//!   caller vouches for, and whose contents check out, are ever loaded ([`cache`]).
//! * [`map_call_error`] is the one place wasmtime failures become framework errors.

mod cache;
pub mod clock;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use corlith_core::{Error, Identifier, Result};
use sha2::{Digest, Sha256};
use wasmtime::component::{
    Component, HasSelf, InstancePre, Linker, ResourceTable, ResourceTableError,
};
use wasmtime::{
    Config, Engine, ResourceLimiter, Store, StoreLimits, StoreLimitsBuilder, Trap, UpdateDeadline,
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use self::cache::DiskCache;
pub use self::cache::{CachedArtifact, CompileCacheStats};
pub use self::clock::GUEST_CLOCK_RESOLUTION;
use crate::admission::{Clock, SiteAdmission, SystemClock};
use crate::bindings::corlith::plugin::types as wit;
use crate::bindings::{current, v0_1, v0_2};
use crate::broker::Broker;
use crate::capability::Capability;
use crate::compat;
use crate::declared::Declared;
use crate::host::Host;
use crate::interface::InterfaceVersion;
use crate::limits::Limits;
use crate::scope::Origin;

/// How often the epoch advances. Wasm yields to the executor at this granularity and the
/// deadline is enforced with this precision.
const EPOCH_TICK: Duration = Duration::from_millis(5);
/// The hook a version is probed with before it is swapped in (`plugin` is a reserved
/// namespace, so no plugin subscribes to it).
pub const PROBE_HOOK: &str = "plugin.probe";
/// Native stack available to wasm frames; recursion beyond it traps.
const MAX_WASM_STACK: usize = 512 * 1024;

/// The stack a guest and the host's own work for it run on. Saving content as a person is as
/// deep as the save of a request, whose thread has [`MAX_WASM_STACK`] more to itself; without
/// optimisation it is several times that. Pages never touched cost no memory.
const ASYNC_STACK: usize = if cfg!(debug_assertions) {
    32 * 1024 * 1024
} else {
    4 * 1024 * 1024
};

/// A failure raised by the host to abort a plugin call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SandboxTrap {
    HostCallLimit(u32),
}

impl std::fmt::Display for SandboxTrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HostCallLimit(max) => write!(f, "host call limit: more than {max} imports"),
        }
    }
}

impl std::error::Error for SandboxTrap {}

/// Store data for one call.
pub(crate) struct CallState {
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: Limiter,
    pub(crate) broker: Broker,
}

impl std::fmt::Debug for CallState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallState")
            .field("broker", &self.broker)
            .finish_non_exhaustive()
    }
}

impl WasiView for CallState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// [`StoreLimits`] (instance, table and memory counts, per-memory and per-table caps)
/// plus a *total* budget: wasmtime applies `memory_size` and `table_elements` to each
/// memory and table separately, so a component with several memories could otherwise use
/// `max_memories` times the configured ceiling. This limiter adds every memory's and every
/// table's growth up and refuses (trapping) once the sum would pass the budget. It also
/// records that a request was refused, so the trap is reported as `memory limit`.
struct Limiter {
    inner: StoreLimits,
    memory_total: usize,
    memory_budget: usize,
    table_total: usize,
    table_budget: usize,
    exceeded: bool,
}

impl Limiter {
    fn new(limits: &Limits) -> Self {
        Self {
            inner: StoreLimitsBuilder::new()
                .memory_size(limits.max_memory_bytes)
                .table_elements(limits.max_table_elements)
                .instances(limits.max_instances)
                .tables(limits.max_tables)
                .memories(limits.max_memories)
                .trap_on_grow_failure(true)
                .build(),
            memory_total: 0,
            memory_budget: limits.max_memory_bytes,
            table_total: 0,
            table_budget: limits.max_table_elements,
            exceeded: false,
        }
    }

    /// Account for growing one memory or table from `current` to `desired` against the
    /// running `total`, then let `inner` apply its own checks.
    fn grow(
        total: &mut usize,
        budget: usize,
        exceeded: &mut bool,
        current: usize,
        desired: usize,
        inner: impl FnOnce() -> wasmtime::Result<bool>,
    ) -> wasmtime::Result<bool> {
        let next = total.saturating_add(desired.saturating_sub(current));
        if next > budget {
            *exceeded = true;
            return Err(wasmtime::Error::msg(format!(
                "growth past the store budget of {budget}"
            )));
        }
        let allowed = inner();
        if matches!(allowed, Ok(true)) {
            *total = next;
        } else {
            *exceeded = true;
        }
        allowed
    }
}

impl ResourceLimiter for Limiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let inner = &mut self.inner;
        Self::grow(
            &mut self.memory_total,
            self.memory_budget,
            &mut self.exceeded,
            current,
            desired,
            || inner.memory_growing(current, desired, maximum),
        )
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let inner = &mut self.inner;
        Self::grow(
            &mut self.table_total,
            self.table_budget,
            &mut self.exceeded,
            current,
            desired,
            || inner.table_growing(current, desired, maximum),
        )
    }

    fn instances(&self) -> usize {
        self.inner.instances()
    }

    fn tables(&self) -> usize {
        self.inner.tables()
    }

    fn memories(&self) -> usize {
        self.inner.memories()
    }
}

/// The pre-linked exports of one component, in the world of the interface version it was
/// built against. This enum is the adapter between interface versions: adding a version
/// adds a variant, dropping one removes it.
#[derive(Clone)]
enum WorldPre {
    Current(current::PluginPre<CallState>),
    V0_2(v0_2::PluginPre<CallState>),
    V0_1(v0_1::PluginPre<CallState>),
}

impl WorldPre {
    fn interface(&self) -> InterfaceVersion {
        match self {
            Self::Current(_) => InterfaceVersion::CURRENT,
            Self::V0_2(_) => InterfaceVersion::V0_2,
            Self::V0_1(_) => InterfaceVersion::V0_1,
        }
    }

    /// Instantiate in `store` and make `call`, translating to and from older worlds.
    async fn call(&self, store: &mut Store<CallState>, call: Call) -> wasmtime::Result<GuestReply> {
        match self {
            Self::Current(pre) => {
                let instance = pre.instantiate_async(&mut *store).await?;
                match call {
                    Call::Hook { hook, payload } => instance
                        .call_handle_hook(&mut *store, &hook, &payload)
                        .await
                        .map(|result| result.map(Reply::Hook)),
                    Call::Request(request) => instance
                        .call_handle_request(&mut *store, &request)
                        .await
                        .map(|result| result.map(Reply::Request)),
                    Call::Job { name, payload } => instance
                        .call_handle_job(&mut *store, &name, &payload)
                        .await
                        .map(|result| result.map(|()| Reply::Job)),
                    Call::Action { name, call } => instance
                        .call_handle_action(&mut *store, &name, &call)
                        .await
                        .map(|result| result.map(Reply::Action)),
                }
            }
            Self::V0_2(pre) => {
                let instance = pre.instantiate_async(&mut *store).await?;
                let result = match call {
                    Call::Hook { hook, payload } => instance
                        .call_handle_hook(&mut *store, &hook, &payload)
                        .await?
                        .map(Reply::Hook),
                    Call::Request(request) => instance
                        .call_handle_request(&mut *store, &compat::v0_2::request_to(request))
                        .await?
                        .map(|response| Reply::Request(compat::v0_2::response_from(response))),
                    Call::Job { .. } | Call::Action { .. } => return Ok(Err(not_exported())),
                };
                Ok(result.map_err(compat::v0_2::error_from))
            }
            Self::V0_1(pre) => {
                let instance = pre.instantiate_async(&mut *store).await?;
                let result = match call {
                    Call::Hook { hook, payload } => instance
                        .call_handle_hook(&mut *store, &hook, &payload)
                        .await?
                        .map(Reply::Hook),
                    Call::Request(request) => instance
                        .call_handle_request(&mut *store, &compat::v0_1::request_to(request))
                        .await?
                        .map(|response| Reply::Request(compat::v0_1::response_from(response))),
                    Call::Job { .. } | Call::Action { .. } => return Ok(Err(not_exported())),
                };
                Ok(result.map_err(compat::v0_1::error_from))
            }
        }
    }
}

/// Interface versions before 0.3 have no `handle-job` and no `handle-action`.
fn not_exported() -> wit::PluginError {
    wit::PluginError {
        code: crate::broker::codes::UNAVAILABLE.to_owned(),
        message: "the plugin's interface version has no jobs or actions".to_owned(),
    }
}

type GuestReply = std::result::Result<Reply, wit::PluginError>;

/// A compiled, pre-linked plugin component.
#[derive(Clone)]
pub struct CompiledPlugin {
    pre: WorldPre,
    digest: [u8; 32],
}

impl std::fmt::Debug for CompiledPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledPlugin")
            .field("digest", &hex::encode(self.digest))
            .field("interface", &self.interface())
            .finish()
    }
}

impl CompiledPlugin {
    /// SHA-256 of the component bytes.
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    /// The interface version the component was built against.
    pub fn interface(&self) -> InterfaceVersion {
        self.pre.interface()
    }
}

/// Who is calling and with what authority.
#[derive(Clone)]
pub struct CallContext {
    pub plugin: Identifier,
    pub granted: Arc<BTreeSet<Capability>>,
    pub host: Arc<dyn Host>,
    pub limits: Limits,
    /// What the plugin's manifest declares, for the imports that name it.
    pub declared: Arc<Declared>,
    /// Whose request it answers, and through which packages it came.
    pub origin: Origin,
    /// What the call is charged to; `None` for one that was not admitted (a start probe).
    pub(crate) seat: Option<crate::admission::SharedSeat>,
}

impl std::fmt::Debug for CallContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallContext")
            .field("plugin", &self.plugin)
            .field("granted", &self.granted)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

enum Call {
    Hook { hook: String, payload: String },
    Request(wit::Request),
    Job { name: String, payload: String },
    Action { name: String, call: String },
}

enum Reply {
    Hook(String),
    Request(wit::Response),
    Job,
    Action(String),
}

/// Compiled components by wasm digest, with the cache entry vouched for (if any) and when
/// it was last used.
type MemoryCache = HashMap<[u8; 32], (CompiledPlugin, Option<CachedArtifact>, u64)>;

/// Compiled components kept in memory at once; the least recently used goes first. Bounds
/// what uploading many distinct packages (for example staged candidates) can pin in
/// memory.
const MAX_COMPILED_IN_MEMORY: usize = 64;

/// The process-wide engine, linker and compilation cache.
pub struct Runtime {
    engine: Engine,
    linker: Linker<CallState>,
    compiled: Mutex<MemoryCache>,
    disk: Option<DiskCache>,
    ticker: Arc<AtomicBool>,
    uses: AtomicU64,
    /// The admission state of each site (plugin directory) whose managers run on this
    /// runtime: it outlives every manager, so rebuilding one never resets a plugin's
    /// breaker, budget or counters (see [`crate::admission`]).
    sites: Mutex<HashMap<PathBuf, Weak<SiteAdmission>>>,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime").finish_non_exhaustive()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.ticker.store(true, Ordering::Relaxed);
    }
}

impl Runtime {
    /// Build an engine with fuel metering and epoch interruption, and the linker holding
    /// the plugin host imports (every supported interface version) plus locked-down WASI.
    /// Compiled code is kept in memory only.
    pub fn new() -> Result<Self> {
        Self::build(None, |_| {})
    }

    /// [`new`](Self::new), plus a persistent compile cache under `dir` (created if needed;
    /// for example `<plugins dir>/.cache`). Use [`compile_cached`](Self::compile_cached)
    /// and keep the returned [`CachedArtifact`] in trusted state to benefit from it: an
    /// entry is only ever loaded when the caller vouches for its digest.
    pub fn with_compile_cache(dir: impl AsRef<Path>) -> Result<Self> {
        Self::build(Some(dir.as_ref()), |_| {})
    }

    /// `configure` exists for tests that need a different engine configuration.
    fn build(cache_dir: Option<&Path>, configure: impl FnOnce(&mut Config)) -> Result<Self> {
        let mut config = Config::new();
        config
            .wasm_component_model(true)
            .consume_fuel(true)
            .epoch_interruption(true)
            .max_wasm_stack(MAX_WASM_STACK)
            .async_stack_size(ASYNC_STACK);
        configure(&mut config);
        let disk = match cache_dir {
            Some(dir) => {
                let (disk, cache) = DiskCache::open(dir)?;
                config.cache(Some(cache));
                Some(disk)
            }
            None => None,
        };
        let engine = Engine::new(&config).map_err(Error::internal)?;

        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(Error::internal)?;
        current::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state: &mut CallState| state)
            .map_err(Error::internal)?;
        v0_2::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state: &mut CallState| state)
            .map_err(Error::internal)?;
        v0_1::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state: &mut CallState| state)
            .map_err(Error::internal)?;

        let stop = Arc::new(AtomicBool::new(false));
        spawn_epoch_ticker(engine.clone(), stop.clone())?;
        Ok(Self {
            engine,
            linker,
            compiled: Mutex::new(HashMap::new()),
            disk,
            ticker: stop,
            uses: AtomicU64::new(0),
            sites: Mutex::new(HashMap::new()),
        })
    }

    /// The shared process-wide runtime ("one engine per process").
    pub fn shared() -> Result<Arc<Self>> {
        static SHARED: OnceLock<Arc<Runtime>> = OnceLock::new();
        if let Some(runtime) = SHARED.get() {
            return Ok(runtime.clone());
        }
        let runtime = Arc::new(Self::new()?);
        Ok(SHARED.get_or_init(|| runtime).clone())
    }

    /// Compile and pre-link a component (cached in memory by digest). Fails if the bytes
    /// are not a component, it imports anything beyond one supported plugin world and WASI
    /// p2, or it mixes interface versions.
    pub fn compile(&self, wasm: &[u8]) -> Result<CompiledPlugin> {
        self.compile_cached(wasm, None)
            .map(|(compiled, _)| compiled)
    }

    /// [`compile`](Self::compile), loading the code from the persistent cache when
    /// `trusted` names a valid entry for it. Returns the entry to vouch for from now on
    /// (`None` without a persistent cache or when nothing could be recorded). An entry that
    /// is missing, corrupt, tampered with or stale is never run: the wasm is recompiled.
    pub fn compile_cached(
        &self,
        wasm: &[u8],
        trusted: Option<&CachedArtifact>,
    ) -> Result<(CompiledPlugin, Option<CachedArtifact>)> {
        let digest: [u8; 32] = Sha256::digest(wasm).into();
        let use_now = self.uses.fetch_add(1, Ordering::Relaxed);
        if let Some((compiled, artifact, used)) = self.memory().get_mut(&digest) {
            *used = use_now;
            return Ok((
                compiled.clone(),
                artifact.clone().or_else(|| trusted.cloned()),
            ));
        }
        let (component, artifact) = self.load(wasm, trusted)?;
        let instance_pre = self.linker.instantiate_pre(&component).map_err(|error| {
            Error::plugin(format!("component imports are not supported: {error}"))
        })?;
        let pre = self.match_world(&component, instance_pre)?;
        let compiled = CompiledPlugin { pre, digest };
        let mut memory = self.memory();
        while memory.len() >= MAX_COMPILED_IN_MEMORY {
            let Some(oldest) = memory
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(digest, _)| *digest)
            else {
                break;
            };
            memory.remove(&oldest);
        }
        memory.insert(digest, (compiled.clone(), artifact.clone(), use_now));
        Ok((compiled, artifact))
    }

    /// The admission state of the site whose plugins live in `dir` (see
    /// [`crate::admission`]): the one every live manager of that site uses, or a new one
    /// (with `clock`, or the system clock) when there is none or its limits differ.
    pub(crate) fn site_admission(
        &self,
        dir: &Path,
        limits: &Limits,
        clock: Option<Arc<dyn Clock>>,
    ) -> Arc<SiteAdmission> {
        let mut sites = self.sites.lock().unwrap_or_else(PoisonError::into_inner);
        sites.retain(|_, site| site.strong_count() > 0);
        if let Some(site) = sites.get(dir).and_then(Weak::upgrade)
            && site.limits == *limits
            && clock
                .as_ref()
                .is_none_or(|clock| std::ptr::addr_eq(Arc::as_ptr(clock), Arc::as_ptr(&site.clock)))
        {
            return site;
        }
        let clock = clock.unwrap_or_else(|| Arc::new(SystemClock));
        let site = Arc::new(SiteAdmission::new(*limits, clock));
        sites.insert(dir.to_path_buf(), Arc::downgrade(&site));
        site
    }

    /// Whether `wasm` can be instantiated and answers a harmless call: a probe hook in a
    /// reserved namespace no plugin can subscribe to, with no capability granted (so it
    /// can reach nothing), under the normal limits. A component that traps, runs out of
    /// fuel or time, or cannot be instantiated fails; a guest error is an answer.
    pub(crate) async fn probe(
        &self,
        plugin: &CompiledPlugin,
        id: &Identifier,
        host: Arc<dyn Host>,
        limits: Limits,
    ) -> Result<()> {
        let context = CallContext {
            seat: None,
            plugin: id.clone(),
            granted: Arc::new(BTreeSet::new()),
            host,
            limits,
            declared: Arc::default(),
            origin: Origin::default(),
        };
        match self
            .call_hook(plugin, context, PROBE_HOOK, &serde_json::json!({}))
            .await
        {
            Err(error) if crate::guard::is_fault(&error) => Err(Error::plugin(format!(
                "the plugin failed its start probe: {error}"
            ))),
            _ => Ok(()),
        }
    }

    /// What the persistent compile cache has done so far (`None` without one).
    pub fn compile_cache_stats(&self) -> Option<CompileCacheStats> {
        self.disk.as_ref().map(DiskCache::stats)
    }

    /// Drop a persistent cache entry no record vouches for any more.
    pub fn forget_artifact(&self, artifact: &CachedArtifact) {
        if let Some(disk) = &self.disk {
            disk.remove(artifact);
        }
    }

    /// Every `Component::new` goes through here: with a persistent cache, wasmtime must
    /// only ever see vouched-for, checked entries.
    fn load(
        &self,
        wasm: &[u8],
        trusted: Option<&CachedArtifact>,
    ) -> Result<(Component, Option<CachedArtifact>)> {
        fn invalid(error: wasmtime::Error) -> Error {
            Error::plugin(format!("invalid component: {error}"))
        }
        match &self.disk {
            Some(disk) => disk.compile(&self.engine, wasm, trusted, invalid),
            None => Component::new(&self.engine, wasm)
                .map(|component| (component, None))
                .map_err(invalid),
        }
    }

    /// Find the one supported world the component implements, and refuse components that
    /// import a different interface version than the one they export.
    fn match_world(
        &self,
        component: &Component,
        instance_pre: InstancePre<CallState>,
    ) -> Result<WorldPre> {
        let world = match current::PluginPre::new(instance_pre.clone()) {
            Ok(pre) => WorldPre::Current(pre),
            Err(current_error) => {
                if let Ok(pre) = v0_2::PluginPre::new(instance_pre.clone()) {
                    WorldPre::V0_2(pre)
                } else if let Ok(pre) = v0_1::PluginPre::new(instance_pre) {
                    WorldPre::V0_1(pre)
                } else {
                    return Err(Error::plugin(format!(
                        "component does not export a supported plugin world (supported \
                         interface versions: {}): {current_error}",
                        InterfaceVersion::supported_list()
                    )));
                }
            }
        };
        let interface = world.interface();
        let foreign: Vec<String> = component
            .component_type()
            .imports(&self.engine)
            .map(|(name, _)| name.to_owned())
            .filter(|name| interface.owns_import(name) == Some(false))
            .collect();
        if !foreign.is_empty() {
            return Err(Error::plugin(format!(
                "component exports the {interface} world but imports {}; a component must \
                 be built against one interface version",
                foreign.join(", ")
            )));
        }
        Ok(world)
    }

    /// The `wasi:*` and other interfaces a component imports (diagnostics and tests).
    pub fn component_imports(&self, wasm: &[u8]) -> Result<Vec<String>> {
        let (component, _) = self.load(wasm, None)?;
        Ok(component
            .component_type()
            .imports(&self.engine)
            .map(|(name, _)| name.to_owned())
            .collect())
    }

    /// Invoke `handle-hook`. Returns the guest's JSON result (bounded and validated).
    pub async fn call_hook(
        &self,
        plugin: &CompiledPlugin,
        context: CallContext,
        hook: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let limits = context.limits;
        let payload = payload.to_string();
        if payload.len() > limits.max_payload_bytes {
            return Err(Error::plugin(format!(
                "payload too large: hook payload exceeds {} bytes",
                limits.max_payload_bytes
            )));
        }
        let call = Call::Hook {
            hook: hook.to_owned(),
            payload,
        };
        match self.run(plugin, context, call).await? {
            Reply::Hook(json) => crate::broker::hook_result(&json, &limits),
            _ => Err(Error::internal("mismatched plugin reply")),
        }
    }

    /// Invoke `handle-request`. The response body is bounded; header filtering and UI
    /// validation happen in the manager.
    pub(crate) async fn call_request(
        &self,
        plugin: &CompiledPlugin,
        context: CallContext,
        request: wit::Request,
    ) -> Result<wit::Response> {
        let limits = context.limits;
        if request.body.len() > limits.max_payload_bytes {
            return Err(Error::plugin(format!(
                "payload too large: request body exceeds {} bytes",
                limits.max_payload_bytes
            )));
        }
        match self.run(plugin, context, Call::Request(request)).await? {
            Reply::Request(response) if response.body.len() > limits.max_payload_bytes => {
                Err(Error::plugin(format!(
                    "payload too large: response body exceeds {} bytes",
                    limits.max_payload_bytes
                )))
            }
            Reply::Request(response) => Ok(response),
            _ => Err(Error::internal("mismatched plugin reply")),
        }
    }

    /// Invoke `handle-job`. An error means "try again later".
    pub(crate) async fn call_job(
        &self,
        plugin: &CompiledPlugin,
        context: CallContext,
        name: &str,
        payload: &serde_json::Value,
    ) -> Result<()> {
        let payload = payload.to_string();
        if payload.len() > context.limits.max_payload_bytes {
            return Err(Error::plugin("payload too large: job payload"));
        }
        let call = Call::Job {
            name: name.to_owned(),
            payload,
        };
        match self.run(plugin, context, call).await? {
            Reply::Job => Ok(()),
            _ => Err(Error::internal("mismatched plugin reply")),
        }
    }

    /// Invoke `handle-action`. The answer is bounded JSON; the broker of whoever asked holds
    /// it to the declared shape. The callee's own `invalid`, `not_found` and `conflict` stay
    /// what they are.
    pub(crate) async fn call_action(
        &self,
        plugin: &CompiledPlugin,
        context: CallContext,
        name: &str,
        call: &crate::packages::ActionCall,
    ) -> Result<serde_json::Value> {
        let limits = context.limits;
        let call = serde_json::to_string(call).map_err(Error::internal)?;
        if call.len() > limits.max_payload_bytes {
            return Err(Error::plugin("payload too large: action payload"));
        }
        let call = Call::Action {
            name: name.to_owned(),
            call,
        };
        match self.run(plugin, context, call).await? {
            Reply::Action(json) => crate::broker::hook_result(&json, &limits),
            _ => Err(Error::internal("mismatched plugin reply")),
        }
    }

    /// One sandboxed call: fresh store, limits, instantiate, invoke, map failures.
    async fn run(
        &self,
        plugin: &CompiledPlugin,
        context: CallContext,
        call: Call,
    ) -> Result<Reply> {
        let limits = context.limits;
        let started = Instant::now();
        // An absurd configured timeout must not overflow `Instant`.
        let deadline = started
            .checked_add(limits.timeout)
            .or_else(|| started.checked_add(Duration::from_secs(24 * 60 * 60)))
            .unwrap_or(started);
        let is_request = matches!(call, Call::Request(_));
        let is_action = matches!(call, Call::Action { .. });
        let mut store = self.new_store(context, deadline, is_request)?;

        let invocation = plugin.pre.call(&mut store, call);
        let outcome = tokio::time::timeout_at(deadline.into(), invocation).await;
        let plugin_id = store.data().broker_plugin().clone();
        let result = match outcome {
            Err(_elapsed) => Err(deadline_error(limits.timeout)),
            Ok(Err(error)) => Err(map_call_error(&error, &store, &limits)),
            Ok(Ok(Err(guest_error))) if is_action => Err(action_error(guest_error)),
            Ok(Ok(Err(guest_error))) => Err(request_error(is_request, guest_error)),
            Ok(Ok(Ok(reply))) => Ok(reply),
        };
        if let Err(error) = &result {
            tracing::warn!(
                plugin = %plugin_id,
                elapsed_ms = started.elapsed().as_millis() as u64,
                %error,
                "plugin call failed"
            );
        }
        result
    }

    pub(crate) fn new_store(
        &self,
        context: CallContext,
        deadline: Instant,
        is_request: bool,
    ) -> Result<Store<CallState>> {
        let limits = context.limits;
        // Secret per call: where the coarse clocks step (see `clock`).
        let clock_key: u64 = rand::random();
        let wasi = WasiCtx::builder()
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .monotonic_clock(clock::CoarseMonotonic::new(clock_key))
            .wall_clock(clock::CoarseWall::new(clock_key.rotate_left(32)))
            .build();
        let limiter = Limiter::new(&limits);
        let broker = Broker::new(context, deadline, is_request);
        let mut table = ResourceTable::new();
        table.set_max_capacity(limits.max_resources);
        let mut store = Store::new(
            &self.engine,
            CallState {
                wasi,
                table,
                limiter,
                broker,
            },
        );
        store.limiter(|state| &mut state.limiter);
        store.set_fuel(limits.fuel).map_err(Error::internal)?;
        // Yield to the executor every tick; interrupt once the deadline has passed.
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(move |_| {
            if Instant::now() >= deadline {
                Ok(UpdateDeadline::Interrupt)
            } else {
                // Tokio's own yield, not `UpdateDeadline::Yield`: that one wakes the guest at
                // once, and an executor with a ready task looks for finished I/O and timers only
                // every 61 turns. A thread with one endless guest then served everything that
                // waits for the database or a socket about every 0.4 s.
                Ok(UpdateDeadline::YieldCustom(
                    1,
                    Box::pin(tokio::task::yield_now()),
                ))
            }
        });
        Ok(store)
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, MemoryCache> {
        self.compiled.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CallState {
    fn broker_plugin(&self) -> &Identifier {
        self.broker.plugin()
    }
}

/// Field key of a plugin request's validation error: shown on the plugin's form.
pub const FORM_ERROR_FIELD: &str = "form";

/// A guest's own error. On a request, `invalid` is the visitor's mistake (a validation
/// error shown on the form, 422) and `not_found` a missing page (404); everything else, and
/// every hook failure, is a plugin fault (500, detail only in the log).
fn request_error(is_request: bool, guest_error: wit::PluginError) -> Error {
    match guest_error.code.as_str() {
        crate::broker::codes::INVALID if is_request => {
            Error::invalid(FORM_ERROR_FIELD, guest_error.message)
        }
        crate::broker::codes::NOT_FOUND if is_request => Error::not_found("page"),
        _ => Error::plugin(format!(
            "plugin returned an error: {}: {}",
            guest_error.code, guest_error.message
        )),
    }
}

/// A guest's own error in answer to another package: what is wrong with the question goes
/// back to who asked; everything else is the plugin's fault and stays in the log.
fn action_error(guest_error: wit::PluginError) -> Error {
    let message: String = guest_error.message.chars().take(300).collect();
    match guest_error.code.as_str() {
        crate::broker::codes::INVALID => Error::invalid("payload", message),
        crate::broker::codes::NOT_FOUND => Error::not_found(message),
        crate::broker::codes::CONFLICT => Error::conflict(message),
        _ => request_error(false, guest_error),
    }
}

fn deadline_error(timeout: Duration) -> Error {
    Error::plugin(format!(
        "deadline exceeded: call took longer than {} ms",
        timeout.as_millis()
    ))
}

/// The one mapping from a failed wasmtime call to a framework error, naming the cause:
/// `out of fuel`, `deadline exceeded`, `memory limit`, `host call limit` or `trap`.
fn map_call_error(error: &wasmtime::Error, store: &Store<CallState>, limits: &Limits) -> Error {
    if store.data().limiter.exceeded {
        return Error::plugin(format!(
            "memory limit: plugin exceeded {} bytes of memory (or table limits)",
            limits.max_memory_bytes
        ));
    }
    if let Some(trap) = error.downcast_ref::<SandboxTrap>() {
        return Error::plugin(trap);
    }
    if let Some(ResourceTableError::Full) = error.downcast_ref::<ResourceTableError>() {
        return Error::plugin(format!(
            "resource limit: plugin held more than {} host resources at once",
            limits.max_resources
        ));
    }
    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => Error::plugin(format!(
            "out of fuel: plugin used more than {} units of fuel",
            limits.fuel
        )),
        Some(Trap::Interrupt) => deadline_error(limits.timeout),
        Some(Trap::StackOverflow) => Error::plugin("trap: stack overflow"),
        Some(Trap::UnreachableCodeReached) => {
            Error::plugin("trap: plugin panicked or aborted (unreachable executed)")
        }
        Some(trap) => Error::plugin(format!("trap: {trap}")),
        None => Error::plugin(format!("trap: {error}")),
    }
}

/// Advance the engine epoch every [`EPOCH_TICK`] until `stop` is set.
fn spawn_epoch_ticker(engine: Engine, stop: Arc<AtomicBool>) -> Result<()> {
    std::thread::Builder::new()
        .name("corlith-plugin-epoch".to_owned())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(EPOCH_TICK);
                engine.increment_epoch();
            }
        })
        .map(|_| ())
        .map_err(|error| Error::internal(format!("could not start epoch ticker: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;
    use crate::testing::{MemoryHost, example_guest};

    fn wasm(name: &str) -> Vec<u8> {
        example_guest(name).expect("example guest")
    }

    fn context_for(id: &str) -> CallContext {
        CallContext {
            seat: None,
            plugin: Identifier::new(id).expect("id"),
            granted: Arc::new(
                ["log", "kv"]
                    .into_iter()
                    .map(|c| c.parse().expect("capability"))
                    .collect(),
            ),
            host: Arc::new(MemoryHost::new()),
            limits: Limits::default(),
            declared: Arc::default(),
            origin: Origin::default(),
        }
    }

    /// Call hello's `page.props` hook through `compiled`: proves the loaded code is hello's.
    async fn hello_answers(runtime: &Runtime, compiled: &CompiledPlugin) -> bool {
        let context = context_for("hello");
        runtime
            .call_hook(compiled, context, "page.props", &serde_json::json!({}))
            .await
            .is_ok_and(|value| value["hello"] == "Hello, world!")
    }

    fn stats(hits: u64, compiled: u64, rejected: u64) -> Option<CompileCacheStats> {
        Some(CompileCacheStats {
            hits,
            compiled,
            rejected,
        })
    }

    /// A cache directory holding verified entries for hello and hostile.
    fn seeded() -> (tempfile::TempDir, CachedArtifact, CachedArtifact) {
        let dir = tempfile::tempdir().expect("tempdir");
        let runtime = Runtime::with_compile_cache(dir.path()).expect("runtime");
        let (_, hello) = runtime
            .compile_cached(&wasm("hello"), None)
            .expect("compiles");
        let (_, hostile) = runtime
            .compile_cached(&wasm("hostile"), None)
            .expect("compiles");
        assert_eq!(runtime.compile_cache_stats(), stats(0, 2, 0));
        (
            dir,
            hello.expect("hello recorded"),
            hostile.expect("hostile recorded"),
        )
    }

    #[tokio::test]
    async fn verified_cache_entries_are_loaded_instead_of_compiled() {
        let (dir, hello, _) = seeded();
        let runtime = Runtime::with_compile_cache(dir.path()).expect("runtime");
        let (compiled, vouched) = runtime
            .compile_cached(&wasm("hello"), Some(&hello))
            .expect("loads");
        assert_eq!(vouched.as_ref(), Some(&hello));
        assert_eq!(runtime.compile_cache_stats(), stats(1, 0, 0));
        assert!(hello_answers(&runtime, &compiled).await);
        // Without a vouched-for entry, the store is never consulted.
        let fresh = Runtime::with_compile_cache(dir.path()).expect("runtime");
        fresh
            .compile_cached(&wasm("hello"), None)
            .expect("compiles");
        assert_eq!(fresh.compile_cache_stats(), stats(0, 1, 0));
        // And a runtime without a cache reports none.
        assert_eq!(Runtime::new().expect("runtime").compile_cache_stats(), None);
    }

    #[tokio::test]
    async fn bad_cache_entries_fail_closed_and_recompile() {
        type Tamper = fn(&Path, &CachedArtifact, &CachedArtifact) -> CachedArtifact;
        let cases: [(&str, Tamper, Option<CompileCacheStats>); 6] = [
            (
                "flipped byte",
                |dir, hello, _| {
                    let path = dir
                        .join("artifacts")
                        .join(&hello.component_sha256)
                        .join(&hello.sha256);
                    let mut bytes = std::fs::read(&path).expect("read");
                    let middle = bytes.len() / 2;
                    bytes[middle] ^= 0x40;
                    std::fs::write(&path, bytes).expect("write");
                    hello.clone()
                },
                stats(0, 1, 1),
            ),
            (
                "another component's entry under this digest",
                |dir, hello, hostile| {
                    let store = dir.join("artifacts");
                    std::fs::copy(
                        store.join(&hostile.component_sha256).join(&hostile.sha256),
                        store.join(&hello.component_sha256).join(&hello.sha256),
                    )
                    .expect("copy");
                    hello.clone()
                },
                stats(0, 1, 1),
            ),
            (
                "record with a traversal key",
                |_, hello, _| CachedArtifact {
                    key: "modules/../../../../evil".to_owned(),
                    ..hello.clone()
                },
                stats(0, 1, 1),
            ),
            (
                "record with a traversal digest",
                |_, hello, _| CachedArtifact {
                    sha256: "../../../../../plugins.json".to_owned(),
                    ..hello.clone()
                },
                stats(0, 1, 1),
            ),
            (
                "record naming a different component's valid entry",
                |_, _, hostile| hostile.clone(),
                stats(0, 1, 1),
            ),
            (
                "entry missing from the store",
                |dir, hello, _| {
                    std::fs::remove_file(
                        dir.join("artifacts")
                            .join(&hello.component_sha256)
                            .join(&hello.sha256),
                    )
                    .expect("remove");
                    hello.clone()
                },
                stats(0, 1, 0),
            ),
        ];
        for (case, tamper, expected) in cases {
            let (dir, hello, hostile) = seeded();
            let record = tamper(dir.path(), &hello, &hostile);
            let runtime = Runtime::with_compile_cache(dir.path()).expect("runtime");
            let (compiled, vouched) = runtime
                .compile_cached(&wasm("hello"), Some(&record))
                .unwrap_or_else(|error| panic!("{case}: {error}"));
            assert_eq!(runtime.compile_cache_stats(), expected, "{case}");
            assert!(hello_answers(&runtime, &compiled).await, "{case}");
            // A good entry was recorded again, and the next process loads it.
            let vouched = vouched.unwrap_or_else(|| panic!("{case}: nothing recorded"));
            let next = Runtime::with_compile_cache(dir.path()).expect("runtime");
            let (compiled, _) = next
                .compile_cached(&wasm("hello"), Some(&vouched))
                .expect("loads");
            assert_eq!(next.compile_cache_stats(), stats(1, 0, 0), "{case}");
            assert!(hello_answers(&next, &compiled).await, "{case}");
        }
    }

    #[tokio::test]
    async fn a_different_engine_configuration_never_loads_stale_code() {
        let (dir, hello, _) = seeded();
        // Code generation settings are part of wasmtime's cache key, as is its version.
        let other = Runtime::build(Some(dir.path()), |config| {
            config.cranelift_opt_level(wasmtime::OptLevel::None);
        })
        .expect("runtime");
        let (compiled, vouched) = other
            .compile_cached(&wasm("hello"), Some(&hello))
            .expect("compiles");
        assert_eq!(other.compile_cache_stats(), stats(0, 1, 1));
        let vouched = vouched.expect("recorded");
        assert_ne!(vouched.key, hello.key);
        assert!(hello_answers(&other, &compiled).await);
    }

    #[test]
    fn components_must_use_one_interface_version() {
        let runtime = Runtime::new().expect("runtime");
        for (name, interface) in [
            ("hello", InterfaceVersion::V0_3),
            ("previous", InterfaceVersion::V0_2),
            ("legacy", InterfaceVersion::V0_1),
        ] {
            let compiled = runtime.compile(&wasm(name)).expect("compiles");
            assert_eq!(compiled.interface(), interface, "{name}");
            assert!(format!("{compiled:?}").contains("interface"));
        }
        // Not a component at all.
        let error = runtime.compile(b"\0asm\x01\0\0\0").expect_err("module");
        assert!(error.to_string().contains("invalid component"), "{error}");
    }

    /// Several memories (or tables) share one budget: each alone may stay under the
    /// per-memory cap while their sum may not pass it.
    #[test]
    fn the_memory_and_table_budgets_are_totals() {
        let limits = Limits {
            max_memory_bytes: 10 * 65_536,
            max_table_elements: 100,
            ..Limits::default()
        };
        let mut limiter = Limiter::new(&limits);
        // Memory A grows to 6 pages, memory B to 4: exactly the budget.
        assert!(limiter.memory_growing(0, 6 * 65_536, None).expect("ok"));
        assert!(limiter.memory_growing(0, 4 * 65_536, None).expect("ok"));
        assert!(!limiter.exceeded);
        // One more page anywhere is refused (each memory alone is still under the cap).
        assert!(
            limiter
                .memory_growing(4 * 65_536, 5 * 65_536, None)
                .is_err()
        );
        assert!(limiter.exceeded);
        let mut limiter = Limiter::new(&limits);
        assert!(limiter.table_growing(0, 60, None).expect("ok"));
        assert!(limiter.table_growing(0, 40, None).expect("ok"));
        assert!(limiter.table_growing(40, 41, None).is_err());
        // The per-memory cap still applies on its own.
        let mut limiter = Limiter::new(&limits);
        assert!(limiter.memory_growing(0, 11 * 65_536, None).is_err());
    }

    fn guest(code: &str, message: &str) -> wit::PluginError {
        wit::PluginError {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }

    #[test]
    fn guest_errors_on_requests_keep_their_meaning() {
        let invalid = request_error(true, guest("invalid", "name is required"));
        let Error::Validation(errors) = invalid else {
            panic!("validation expected, got {invalid:?}");
        };
        assert_eq!(
            errors.iter().collect::<Vec<_>>(),
            [(
                FORM_ERROR_FIELD,
                &[corlith_core::Text::plain("name is required")][..]
            )]
        );
        assert!(matches!(
            request_error(true, guest("not_found", "item 7")),
            Error::NotFound(what) if what == "page"
        ));
        let other = request_error(true, guest("capability_denied", "kv"));
        assert!(matches!(&other, Error::Plugin(m) if m.contains("capability_denied: kv")));
        assert_eq!(other.status(), 500);
    }

    #[test]
    fn guest_errors_in_hooks_are_plugin_faults() {
        for code in ["invalid", "not_found", "plugin"] {
            assert!(matches!(
                request_error(false, guest(code, "x")),
                Error::Plugin(_)
            ));
        }
    }

    /// Hold a single-threaded executor with `endless` guests that never wait for anything; how
    /// long twenty timers of 1 ms took one after another meanwhile, and ten calls of another
    /// guest.
    async fn beside_endless_guests(endless: usize) -> (Duration, Duration) {
        let runtime = Arc::new(Runtime::new().expect("runtime"));
        let compiled = |name: &str| Arc::new(runtime.compile(&wasm(name)).expect("compiles"));
        let (hostile, hello) = (compiled("hostile"), compiled("hello"));
        let limit = Duration::from_secs(8);
        let context = move |id: &str| {
            let mut context = context_for(id);
            context.limits.fuel = u64::MAX;
            context.limits.timeout = limit;
            context
        };
        let mut running = tokio::task::JoinSet::new();
        for _ in 0..endless {
            let (runtime, hostile) = (Arc::clone(&runtime), Arc::clone(&hostile));
            running.spawn(async move {
                let started = Instant::now();
                let payload = serde_json::json!({});
                let answer = runtime
                    .call_hook(&hostile, context("hostile"), "hostile.loop", &payload)
                    .await;
                (
                    answer.expect_err("never answers").to_string(),
                    started.elapsed(),
                )
            });
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        let started = Instant::now();
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let timers = started.elapsed();
        let started = Instant::now();
        for _ in 0..10 {
            assert!(hello_answers(&runtime, &hello).await);
        }
        let calls = started.elapsed();
        eprintln!("{endless} endless: 20 timers {timers:?}, 10 calls {calls:?}");
        assert_eq!(running.len(), endless);
        assert!(running.try_join_next().is_none(), "one ended early");
        // They end by their own limit all the same.
        while let Some(ended) = running.join_next().await {
            let (error, took) = ended.expect("no panic");
            assert!(error.contains("deadline exceeded"), "{error}");
            assert!(took >= limit && took < limit * 2, "{took:?}");
        }
        (timers, calls)
    }

    /// Measured on a loaded machine in a debug build: one endless guest made each timer wait
    /// 478 ms while the guest was woken at once after a tick (61 turns of the executor);
    /// yielding through tokio, 7 ms, and 28 ms beside three endless guests: one tick each.
    #[tokio::test(flavor = "current_thread")]
    async fn endless_guests_leave_the_executor_to_others() {
        for endless in [1, 3] {
            let (timers, calls) = beside_endless_guests(endless).await;
            eprintln!("{endless} endless: 20 timers {timers:?}, 10 calls {calls:?}");
            assert!(
                timers < Duration::from_secs(2),
                "{endless}: timers {timers:?}"
            );
            assert!(calls < Duration::from_secs(2), "{endless}: calls {calls:?}");
        }
    }
}
