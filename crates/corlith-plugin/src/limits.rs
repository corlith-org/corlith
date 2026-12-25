//! Every resource ceiling a plugin call runs under, in one place.

use std::time::Duration;

use corlith_core::settings::PluginSettings;

/// Ceilings applied to each call into a plugin (a hook invocation or a request).
///
/// The first three come from [`PluginSettings`]; the rest are fixed defaults that keep a
/// hostile guest from exhausting host memory through the import or export boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// WebAssembly fuel (roughly instructions) per call.
    pub fuel: u64,
    /// Linear-memory ceiling per call: the sum over all of the component's memories (the
    /// sandbox's own limiter adds them up; wasmtime's `StoreLimits` alone would apply it to
    /// each memory separately).
    pub max_memory_bytes: usize,
    /// Wall-clock ceiling per call, including time spent awaiting host imports.
    pub timeout: Duration,
    /// Largest hook payload/result and request/response body, in either direction.
    pub max_payload_bytes: usize,
    /// Host import calls a single plugin call may make.
    pub max_host_calls: u32,
    /// Longest `kv` key (and entity id / config key), in bytes. Equal to the kernel key/value
    /// store's own limit, so a key the broker accepts is never refused by the store.
    pub max_kv_key_bytes: usize,
    /// Largest `kv` value, measured as the JSON string the store keeps (quotes and escapes
    /// included), so the broker is never more permissive than the store.
    pub max_kv_value_bytes: usize,
    /// Most keys one `kv-list` returns.
    pub max_kv_list: usize,
    /// Longer log messages are truncated.
    pub max_log_bytes: usize,
    /// Log output one call may write; later messages of that call are dropped.
    pub max_log_bytes_per_call: usize,
    /// Largest `http-fetch` response body.
    pub max_http_response_bytes: usize,
    /// Core instances / tables / memories per store, and table elements per store (the
    /// sum over all tables).
    pub max_instances: usize,
    pub max_tables: usize,
    pub max_memories: usize,
    pub max_table_elements: usize,
    /// Host-side WASI resources (streams, pollables...) live at once in one call. These are
    /// host allocations outside linear memory, so they are capped separately.
    pub max_resources: usize,
    /// Permit plain `http://` for `http-fetch`. Development only.
    pub allow_insecure_http: bool,
    /// Running slots of one site, for calls that compute (one that waits for the host may give its
    /// slot back, see `max_waiting_calls`), split into lanes (see
    /// [`crate::admission`]): one per principal partition for restriction, veto and alter
    /// hooks (each a sixth; they wait, never refuse), one for page decoration and routes
    /// (a sixth, with a sixth of `max_queued_calls` waiting; beyond that `busy`, which
    /// skips decoration) and one for background deliveries (a sixth; waits).
    pub max_concurrent_calls: usize,
    pub max_queued_calls: usize,
    /// The calls of any one plugin in any one principal partition (anonymous,
    /// unattributed, authenticated, privileged): running, and waiting for a slot; beyond
    /// that the plugin's calls in that partition fail at once (`busy`).
    pub max_concurrent_calls_per_plugin: usize,
    pub max_queued_calls_per_plugin: usize,
    /// Consecutive sandbox faults (trap, timeout, fuel, memory or host-call limit) after
    /// which a plugin is suspended for `breaker_cooldown` (per principal partition): its
    /// calls fail at once instead of each costing up to the full timeout.
    pub breaker_threshold: u32,
    pub breaker_cooldown: Duration,
    /// Wall-clock time one plugin's calls may run in total per `call_budget_interval`, without
    /// what they wait for the host in a waiting place or at the site's content and library
    /// (concurrent calls add up, calls in flight count), split between the principal
    /// partitions (anonymous 40 %, unattributed, authenticated and privileged 20 % each).
    /// Beyond its share a partition's calls are refused (`budget`) until the interval
    /// ends: a plugin that always answers just under the timeout is still bounded, and
    /// anonymous traffic never uses another partition's share.
    pub call_budget: Duration,
    pub call_budget_interval: Duration,
    /// Calls that wait for the host (the database, another server) at once in one site, without a
    /// running slot and without being charged ([`crate::admission`], "Waiting"): a quarter for each
    /// principal partition, half of that for one plugin. Beyond that a waiting call keeps its slot
    /// and is charged for it. These calls are in memory beside those that hold a slot: with the
    /// defaults 124 at most in a site, each with up to `max_memory_bytes`.
    pub max_waiting_calls: usize,
    /// Turns at the database: host calls for plugins that may be at work on a connection at once
    /// in one site; more wait their turn, shared fairly between plugins and principal classes
    /// (`corlith_plugin::turns`). The kernel sets it to four fifths of its connections. It bounds
    /// key/value, record, settings, mail and job calls. What else a plugin asks for (entities,
    /// content, media, other packages) also uses connections, bounded by its running slots.
    pub max_database_calls: usize,
    /// Time one plugin's calls in one principal partition may be at work at the database, and at
    /// the site's content and library, per
    /// `database_budget_interval`, for each turn the partition may hold: far more than a rush
    /// takes. Beyond it the plugin's own calls are refused (`budget`), nobody else's.
    pub database_budget: Duration,
    pub database_budget_interval: Duration,
    /// Deliveries whose reply cannot change anything (notifications, read-only
    /// deliveries) run off the caller's path, each plugin in a lane of its own of at most
    /// `max_background_calls_per_plugin` (and never more than this) deliveries at once;
    /// more are given to the host to keep ([`crate::Host::keep_notification`]) or, for counts
    /// and read-only deliveries, dropped, logged and counted for that plugin.
    /// Each runs with `background_timeout` (or `timeout`, if shorter).
    pub max_background_calls: usize,
    pub background_timeout: Duration,
    /// Background deliveries of any one plugin running or waiting at once (its own lane,
    /// at most `max_background_calls`); beyond that its deliveries are kept or dropped, and those counted
    /// for that plugin alone ([`crate::AdmissionStats::dropped_background`]).
    pub max_background_calls_per_plugin: usize,
    /// How long a restriction-class decision (`access`, `restrict_query`, `validate`,
    /// `before_delete`) answers the same delivered payload without running the plugin again,
    /// and how long it may answer instead of a failed call (see
    /// [`crate::admission`]). Zero turns the cache off.
    pub decision_ttl: Duration,
    pub decision_stale_ttl: Duration,
    /// Cached decisions kept per plugin.
    pub max_cached_decisions: usize,
    /// Candidates staged for review at once in one site, and per signing key; see
    /// [`crate::PluginManager::install`] (staging hygiene).
    pub max_staged_candidates: usize,
    pub max_staged_per_publisher: usize,
    /// A newly activated version (an upgrade, approval, activation or rollback that
    /// replaced a running version) is on probation for this long: if it traps or times out
    /// `probation_faults` times in that window it is rolled back to the version it
    /// replaced (when that one restricts at least as much) and staged for review (see
    /// [`crate::PluginManager::enforce_probation`]). A start probe cannot prove good
    /// behaviour; this bounds the damage of a release that misbehaves only on real calls.
    /// Zero turns probation off.
    pub probation: Duration,
    pub probation_faults: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self::from_settings(&PluginSettings::default())
    }
}

impl Limits {
    /// The fewest connections with which one turn at the database is the administrators' alone.
    pub const ENOUGH_CONNECTIONS: u32 = 3;

    /// With as many turns at the database as a site with `connections` can spare: four fifths, so
    /// that something is left for the site itself, but four where there are four connections, one
    /// for each class. (The fourth is the administrators': visitors' calls never hold all.) From
    /// three connections on, one turn is the administrators' alone; with fewer there is a single
    /// turn, and they are only next in its queue.
    #[must_use]
    pub fn sharing_connections(mut self, connections: u32) -> Self {
        let connections = usize::try_from(connections).unwrap_or(usize::MAX);
        let spare = (connections.saturating_mul(4) / 5).max(1);
        self.max_database_calls = if connections >= 4 {
            spare.max(4)
        } else {
            spare
        };
        self
    }

    pub fn from_settings(settings: &PluginSettings) -> Self {
        Self {
            fuel: settings.fuel_per_call,
            max_memory_bytes: usize::try_from(settings.max_memory_bytes).unwrap_or(usize::MAX),
            timeout: Duration::from_millis(settings.call_timeout_ms),
            max_payload_bytes: 1024 * 1024,
            max_host_calls: 1_000,
            max_kv_key_bytes: 255,
            max_kv_value_bytes: 64 * 1024,
            max_kv_list: 1_000,
            max_log_bytes: 4 * 1024,
            max_log_bytes_per_call: 64 * 1024,
            max_http_response_bytes: 1024 * 1024,
            max_instances: 32,
            max_tables: 32,
            max_memories: 4,
            max_table_elements: 100_000,
            max_resources: 1_000,
            allow_insecure_http: false,
            max_concurrent_calls: 64,
            max_queued_calls: 256,
            max_concurrent_calls_per_plugin: 8,
            max_queued_calls_per_plugin: 32,
            breaker_threshold: 5,
            breaker_cooldown: Duration::from_secs(30),
            call_budget: Duration::from_secs(20),
            call_budget_interval: Duration::from_secs(10),
            max_waiting_calls: 64,
            max_database_calls: 8,
            database_budget: Duration::from_secs(45),
            database_budget_interval: Duration::from_secs(60),
            max_background_calls: 32,
            background_timeout: Duration::from_secs(1),
            max_background_calls_per_plugin: 4,
            decision_ttl: Duration::from_secs(5),
            decision_stale_ttl: Duration::from_secs(60),
            max_cached_decisions: 1_024,
            max_staged_candidates: 16,
            max_staged_per_publisher: 4,
            probation: Duration::from_secs(600),
            probation_faults: 3,
        }
    }
}

/// Ceilings applied while reading a plugin package (decompression-bomb and path-abuse
/// defence). Every check happens before anything touches the filesystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Largest accepted `.tar.gz` file.
    pub max_compressed_bytes: usize,
    /// Most tar entries (files and directories).
    pub max_entries: usize,
    /// Largest single file once decompressed.
    pub max_file_bytes: u64,
    /// Largest sum of all files once decompressed.
    pub max_total_bytes: u64,
    /// Longest entry path, and deepest nesting.
    pub max_path_bytes: usize,
    pub max_depth: usize,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_compressed_bytes: 32 * 1024 * 1024,
            max_entries: 512,
            max_file_bytes: 32 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024,
            max_path_bytes: 200,
            max_depth: 8,
        }
    }
}
