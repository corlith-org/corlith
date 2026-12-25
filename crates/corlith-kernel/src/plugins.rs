//! [`Plugins`]: the running site's plugin manager, kept in step with the database.
//!
//! Plugin state (installed versions, status, grants) lives in the `plugin_state` table
//! with a revision counter. Every save is a compare-and-swap on that revision
//! ([`PluginStateTable`]), so a process holding stale state can never overwrite a change
//! made elsewhere (another server instance, or the command line); it gets a conflict
//! instead. Each process notices changes made elsewhere by comparing the stored revision
//! with the one it loaded — before every plugin operation, before every plugin request,
//! and on an interval ([`crate::governance::plugins::spawn_watch`]) — and then rebuilds its manager from the
//! stored state. The check is one indexed single-row read, so polling is cheap and works
//! on any database (no notification channel is needed).
//!
//! [`Plugins::overview`] is what administrators see of each plugin (admin page and command
//! line alike): versions, dependencies, enabled dependents, interface version and
//! deprecation notices, and one [`TrustState`] combining the signature with a check of the
//! installed files against the digests recorded at install ([`Integrity`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::hooks::HookHandler;
use corlith_core::settings::{InstallGateSetting, PluginSettings, SecretText};
use corlith_core::{Error, HookBus, Identifier, Message, PermissionRegistry, Result, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp};
use corlith_entity::KvLimits;
use corlith_plugin::hook_policy::{Effect, HookPolicy};
use corlith_plugin::host::Host;
use corlith_plugin::manifest::{ConfigType, provider_for};
use corlith_plugin::{
    Clock, DisableConfirmation, InstallDecision, InstallGate, InstallGateRef, InstallPolicy,
    InstallReview, InstalledPlugin, InstalledVersion, LedgerEntry, Limits, ManagerOptions, Package,
    PluginAsset, PluginManager, PluginRequest, PluginResponse, PluginReview, PluginServices,
    PluginState, PluginStateStore, PluginStatus, ReleaseAgePolicy, Runtime, Sbom, TrustAnchors,
    UndatedRelease, Verification,
};
use serde::Serialize;
use serde_json::Value;

/// How often a running server checks for plugin changes made elsewhere by default.
pub const DEFAULT_WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// What a stale save reports.
/// The field a refused removal of a security-critical plugin is reported on, and the
/// list the admin interface and the command line send back to confirm it.
pub const REMOVAL_FIELD: &str = "confirm_restrictions";

pub const STALE_STATE: &str = "Plugins were changed elsewhere (by another server or the command line) \
     since this page was loaded. The list has been refreshed; please try again.";

/// The message of [`STALE_STATE`], shown in the language of the request.
pub fn stale_state() -> Message {
    msg!("kernel-plugins-stale-state")
}

/// The plugin state table and its one row.
pub const STATE_TABLE: &str = "plugin_state";
const TABLE: &str = STATE_TABLE;
const ROW: i32 = 1;

/// The stored revision of the plugin state (0 when nothing was saved yet).
pub async fn stored_revision(db: &Db) -> Result<i64> {
    let row: Option<(i64,)> = db
        .fetch_optional(
            &Query::select()
                .column("revision")
                .from(TABLE)
                .and_where(Expr::col("id").eq(ROW))
                .to_owned(),
        )
        .await?;
    Ok(row.map_or(0, |(revision,)| revision))
}

/// [`PluginStateStore`] in the `plugin_state` table. Remembers the revision it last loaded
/// or saved; a save succeeds only if the stored revision is still that one.
#[derive(Debug)]
pub struct PluginStateTable {
    db: Db,
    /// The authority gate's transaction this store writes in while a gated lifecycle
    /// change runs ([`Plugins::in_gate`]): the state, the ledger and the audit record
    /// commit together.
    joined: Mutex<Option<Db>>,
    seen: Mutex<i64>,
    /// Plugin ids in the state last loaded or saved (what the manager may have registered).
    ids: Mutex<BTreeSet<Identifier>>,
    /// Ids of the installed packages that run code (plugins, not themes).
    code_ids: Mutex<BTreeSet<Identifier>>,
    /// Ids of those an administrator switched off; not of one that is held back by the host.
    off_ids: Mutex<BTreeSet<Identifier>>,
    /// Ledger appends made while no gate transaction was joined (sixth review: the ledger is a
    /// linear chain, so every append must happen under the authority gate's lock).
    outside_gate: Arc<std::sync::atomic::AtomicUsize>,
    /// Whether this store wrote anything (a state save or a ledger append) since the flag was
    /// last taken ([`take_wrote`](Self::take_wrote)): an open under the gate commits only then.
    wrote: std::sync::atomic::AtomicBool,
}

impl PluginStateTable {
    pub fn new(db: Db) -> Self {
        Self {
            db,
            joined: Mutex::new(None),
            seen: Mutex::new(0),
            ids: Mutex::new(BTreeSet::new()),
            code_ids: Mutex::new(BTreeSet::new()),
            off_ids: Mutex::new(BTreeSet::new()),
            outside_gate: Arc::default(),
            wrote: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Whether this store wrote anything since the last call (and reset the flag).
    fn take_wrote(&self) -> bool {
        self.wrote.swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    /// Count appends made outside the gate in `counter` (shared by every store of one
    /// [`Plugins`]).
    fn counting_outside_gate(mut self, counter: Arc<std::sync::atomic::AtomicUsize>) -> Self {
        self.outside_gate = counter;
        self
    }

    /// The handle statements run on: the gate's transaction while one is joined.
    fn db(&self) -> Db {
        self.joined
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| self.db.clone())
    }

    fn join(&self, db: Option<Db>) {
        *self.joined.lock().unwrap_or_else(PoisonError::into_inner) = db;
    }

    /// Plugin ids in the state last loaded or saved.
    pub fn ids(&self) -> BTreeSet<Identifier> {
        self.ids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Ids of the installed packages that run code (themes run none).
    pub fn code_ids(&self) -> BTreeSet<Identifier> {
        self.code_ids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_ids(&self, state: &PluginState) {
        *self.ids.lock().unwrap_or_else(PoisonError::into_inner) =
            state.plugins.keys().cloned().collect();
        *self.off_ids.lock().unwrap_or_else(PoisonError::into_inner) = state
            .plugins
            .iter()
            .filter(|(_, record)| record.status == PluginStatus::Disabled && record.hold.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        *self.code_ids.lock().unwrap_or_else(PoisonError::into_inner) = state
            .plugins
            .iter()
            // A record that holds anything of code counts as code, whatever kind it says
            // (thirteenth review D6: the page cache decision fails closed).
            .filter(|(_, record)| {
                record.kind.is_plugin() || !record.granted.is_empty() || record.artifact.is_some()
            })
            .map(|(id, _)| id.clone())
            .collect();
    }

    /// The revision this store last loaded or saved.
    pub fn seen(&self) -> i64 {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_seen(&self, revision: i64) {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = revision;
    }
}

#[async_trait]
impl PluginStateStore for PluginStateTable {
    async fn load(&self) -> Result<PluginState> {
        let (revision, state) = self.read().await?;
        self.set_seen(revision);
        if let Some(state) = &state {
            self.set_ids(state);
        }
        Ok(state.unwrap_or_default())
    }

    /// The stored state without adopting it: the revision the next save expects, and the
    /// ids, stay as they are.
    async fn peek(&self) -> Result<PluginState> {
        Ok(self.read().await?.1.unwrap_or_default())
    }

    /// Compare-and-swap on the revision, portable to every backend: the first save is a
    /// plain insert (a concurrent first save loses with a unique violation), later ones an
    /// update guarded by the revision they expect (a concurrent save matches no row).
    async fn save(&self, state: &PluginState) -> Result<()> {
        self.swap(state).await
    }

    /// The publisher ledger from its own table ([`LEDGER_TABLE`]), oldest first. Always
    /// `Some`: an empty table beside plugin files or plugin state is what the manager
    /// treats as tampering.
    async fn ledger(&self) -> Result<Option<Vec<LedgerEntry>>> {
        let rows: Vec<(i64, Json<Value>)> = self
            .db()
            .fetch_all(
                &Query::select()
                    .columns(["seq", "entry"])
                    .from(LEDGER_TABLE)
                    .order_by("seq", Order::Asc)
                    .to_owned(),
            )
            .await?;
        rows.into_iter()
            .map(|(seq, Json(entry))| {
                serde_json::from_value(entry).map_err(|error| {
                    Error::config(format!(
                        "publisher ledger entry {seq} is malformed: {error}"
                    ))
                })
            })
            .collect::<Result<Vec<_>>>()
            .map(Some)
    }

    /// Insert `entries` after the last ledger row, in one statement. The only statement
    /// this module issues against the ledger besides the read above: rows are never
    /// updated or deleted (and the database refuses both). Two processes appending at
    /// once collide on `seq`; the loser re-reads the end and tries again.
    async fn append_ledger(&self, entries: &[LedgerEntry]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let values = entries
            .iter()
            .map(|entry| serde_json::to_value(entry).map_err(Error::internal))
            .collect::<Result<Vec<_>>>()?;
        if self
            .joined
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            self.outside_gate
                .fetch_add(entries.len(), std::sync::atomic::Ordering::SeqCst);
            tracing::warn!(
                entries = entries.len(),
                "publisher ledger entries appended outside the authority gate's lock"
            );
        }
        self.wrote.store(true, std::sync::atomic::Ordering::SeqCst);
        let db = self.db();
        let mut attempts = 0;
        loop {
            let (last,): (Option<i64>,) = db
                .fetch_one(
                    &Query::select()
                        .expr(Expr::col("seq").max())
                        .from(LEDGER_TABLE)
                        .to_owned(),
                )
                .await?;
            let first = last.unwrap_or(0) + 1;
            let now = Timestamp::now();
            let mut insert = Query::insert();
            insert
                .into_table(LEDGER_TABLE)
                .columns(["seq", "at", "entry"]);
            for (offset, value) in (0i64..).zip(&values) {
                insert
                    .values([(first + offset).into(), now.into(), value.clone().into()])
                    .map_err(|error| Error::internal(error.to_string()))?;
            }
            // In a savepoint of its own: a collision undoes only this insert (on Postgres it
            // would otherwise abort the gate's whole transaction).
            let mut tx = db.begin().await?;
            match tx.execute(&insert).await {
                Ok(_) => return tx.commit().await,
                Err(error) if corlith_db::unique_violation(&error).is_some() && attempts < 16 => {
                    tx.rollback().await?;
                    attempts += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

/// The insert-only publisher ledger table (see [`crate::system::PLUGIN_LEDGER`]).
pub const LEDGER_TABLE: &str = "plugin_ledger";

impl PluginStateTable {
    /// The stored revision (0 when nothing was saved) and state.
    async fn read(&self) -> Result<(i64, Option<PluginState>)> {
        let row: Option<(i64, Json<Value>)> = self
            .db()
            .fetch_optional(
                &Query::select()
                    .columns(["revision", "state"])
                    .from(TABLE)
                    .and_where(Expr::col("id").eq(ROW))
                    .to_owned(),
            )
            .await?;
        let Some((revision, Json(state))) = row else {
            return Ok((0, None));
        };
        let state = serde_json::from_value(state)
            .map_err(|error| Error::config(format!("stored plugin state is malformed: {error}")))?;
        Ok((revision, Some(state)))
    }

    async fn swap(&self, state: &PluginState) -> Result<()> {
        self.wrote.store(true, std::sync::atomic::Ordering::SeqCst);
        let data = serde_json::to_value(state).map_err(Error::internal)?;
        let expected = self.seen();
        let now = Timestamp::now();
        let saved = if expected == 0 {
            let inserted = self
                .db()
                .execute(
                    &Query::insert()
                        .into_table(TABLE)
                        .columns(["id", "revision", "state", "updated_at"])
                        .values([ROW.into(), 1i64.into(), data.into(), now.into()])
                        .map_err(|error| Error::internal(error.to_string()))?
                        .to_owned(),
                )
                .await;
            match inserted {
                Ok(_) => Some(1),
                Err(error) if corlith_db::unique_violation(&error).is_some() => None,
                Err(error) => return Err(error),
            }
        } else {
            let matched = self
                .db()
                .execute(
                    &Query::update()
                        .table(TABLE)
                        .value("state", data)
                        .value("revision", Expr::col("revision").add(1))
                        .value("updated_at", now)
                        .and_where(Expr::col("id").eq(ROW))
                        .and_where(Expr::col("revision").eq(expected))
                        .to_owned(),
                )
                .await?;
            (matched == 1).then_some(expected + 1)
        };
        match saved {
            Some(revision) => {
                self.set_seen(revision);
                self.set_ids(state);
                Ok(())
            }
            None => Err(Error::conflict(crate::governance::said(stale_state()))),
        }
    }
}

/// Everything needed to (re)open a manager.
#[derive(Clone)]
pub struct PluginWiring {
    pub settings: PluginSettings,
    pub db: Db,
    pub runtime: Arc<Runtime>,
    pub host: Arc<dyn Host>,
    pub hooks: Arc<HookBus>,
    pub permissions: Arc<PermissionRegistry>,
    /// Which hooks plugins may receive: the core rules plus the kernel's own hooks
    /// ([`kernel_hook_policy`]). Shared by every manager this process opens.
    pub hook_policy: Arc<HookPolicy>,
    /// The key/value quota the host enforces per plugin.
    pub kv_limits: KvLimits,
    /// Limits of plugin calls (`None`: from the settings).
    pub limits: Option<Limits>,
    /// Where admission control reads the time (`None`: the system clock; tests inject a
    /// manual one).
    pub clock: Option<Arc<dyn Clock>>,
    /// The authority gate. A manager is opened (at startup, and rebuilt after a change made
    /// elsewhere) under its lock, so whatever the open appends to the publisher ledger or
    /// saves is serialized with every other plugin change (`None`: opened without it; the
    /// application always sets it).
    pub gate: Option<crate::governance::Governance>,
    /// Hold the plugins while the key their ledger was written with is missing
    /// ([`ManagerOptions::needs_its_ledger_key`]).
    pub needs_its_ledger_key: bool,
}

impl std::fmt::Debug for PluginWiring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginWiring")
            .field("dir", &self.settings.dir)
            .finish_non_exhaustive()
    }
}

struct Current {
    manager: Arc<PluginManager>,
    store: Arc<PluginStateTable>,
}

/// The plugin manager of this process, rebuilt whenever the stored state changes.
pub struct Plugins {
    wiring: PluginWiring,
    current: RwLock<Arc<Current>>,
    /// Serializes rebuilds and lifecycle operations in this process.
    lifecycle: tokio::sync::Mutex<()>,
    /// When a request last checked the stored revision (see [`Plugins::refresh_if_due`]).
    checked: std::sync::Mutex<Option<std::time::Instant>>,
    /// The shared decision epoch this process last saw ([`Plugins::sync_decisions`]); -1
    /// before the first check.
    decision_epoch: std::sync::atomic::AtomicI64,
    /// Until when a version this process activated may still fail its probation (a
    /// probation lives in the process that activated the version): the background watch
    /// looks for failures only while it runs ([`Plugins::note_change`]).
    probation_until: Mutex<Option<std::time::Instant>>,
    /// How long a probation lasts ([`Limits::probation`]).
    probation: Duration,
    /// Ledger entries appended while no gate lock was held ([`PluginStateTable`]).
    outside_gate: Arc<std::sync::atomic::AtomicUsize>,
    /// Failed probations this process saw and has not recorded yet (ninth review Z3): kept
    /// here, not in the manager, so a reopen of the manager (another instance's change)
    /// does not forget them.
    failed: Mutex<Vec<corlith_plugin::FailedProbation>>,
}

/// How often a request may check for changes made by other processes; between checks
/// (and while a lifecycle operation runs) requests use the current manager.
pub const REQUEST_CHECK_INTERVAL: Duration = Duration::from_secs(1);

impl std::fmt::Debug for Plugins {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plugins")
            .field("wiring", &self.wiring)
            .finish_non_exhaustive()
    }
}

/// A running plugin's hook handlers reach the bus they are registered on again (through
/// the host's entity service), so the bus and every plugin's sandbox would keep each other,
/// and the database pool, alive forever. When the application lets go of its plugins,
/// their registrations go too. Nothing can reach these plugins any more at that point:
/// the services that owned this value are being dropped.
impl Drop for Plugins {
    fn drop(&mut self) {
        let current = self.current();
        for id in current.store.ids() {
            let provider = provider_for(&id);
            self.wiring.hooks.remove_provider(&provider);
            self.wiring.permissions.remove_provider(&provider);
        }
    }
}

impl Plugins {
    /// Open the manager from the stored state and start the enabled plugins.
    pub async fn open(wiring: PluginWiring) -> Result<Self> {
        let outside_gate = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let current = Self::open_gated(&wiring, &outside_gate, None).await?;
        let probation = wiring
            .limits
            .unwrap_or_else(|| Limits::from_settings(&wiring.settings))
            .probation;
        Ok(Self {
            wiring,
            current: RwLock::new(Arc::new(current)),
            lifecycle: tokio::sync::Mutex::new(()),
            checked: std::sync::Mutex::new(None),
            decision_epoch: std::sync::atomic::AtomicI64::new(-1),
            probation_until: Mutex::new(None),
            probation,
            outside_gate,
            failed: Mutex::new(Vec::new()),
        })
    }

    /// How many publisher ledger entries this process appended while no authority gate lock was
    /// held (0 when every append was serialized by the gate, as the ledger's linear chain needs).
    pub fn ledger_appends_outside_gate(&self) -> usize {
        self.outside_gate.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A gated change committed in this process: a version it activated may now fail its
    /// probation, so the background watch looks for that until the window has passed.
    pub(crate) fn note_change(&self) {
        *self
            .probation_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            Some(std::time::Instant::now() + self.probation + REQUEST_CHECK_INTERVAL);
    }

    /// Remember the failed probations of the current manager (they outlive it), and say
    /// whether any is waiting to be recorded (ninth review Z3).
    pub(crate) fn note_failed_probations(&self) -> bool {
        let seen = self.manager().tripped_probations();
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        for probation in seen {
            if !failed.contains(&probation) {
                failed.push(probation);
            }
        }
        !failed.is_empty()
    }

    /// The failed probations remembered so far.
    pub(crate) fn failed_probations(&self) -> Vec<corlith_plugin::FailedProbation> {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Forget `recorded` failures (their rollback or hold is stored).
    pub(crate) fn forget_failed_probations(&self, recorded: &[corlith_plugin::FailedProbation]) {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|failed| !recorded.contains(failed));
    }

    /// Whether any plugin is installed (enabled or not). Themes do not count: they run no
    /// code, so nothing of theirs can decide what a visitor sees per request.
    pub fn any_installed(&self) -> bool {
        !self.current().store.code_ids().is_empty()
    }

    /// Whether any package is installed, themes included.
    pub fn any_package_installed(&self) -> bool {
        !self.current().store.ids().is_empty()
    }

    /// Whether a version this process activated may still fail its probation (the
    /// probation lives in this process, so only this process can enforce it).
    pub(crate) fn probation_active(&self) -> bool {
        self.probation_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|until| std::time::Instant::now() < until)
    }

    /// Whether the background watch has something to do: a version of this process may
    /// still fail its probation, or a staged release has soaked long enough by `now`
    /// (Unix seconds).
    pub async fn maintenance_due(&self, now: u64) -> Result<bool> {
        let probation = self
            .probation_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|until| std::time::Instant::now() < until);
        if probation || self.note_failed_probations() {
            return Ok(true);
        }
        Ok(self.list().await?.iter().any(|plugin| {
            plugin
                .candidate
                .as_ref()
                .and_then(|candidate| candidate.soak_until)
                .is_some_and(|until| until <= now)
        }))
    }

    /// Open a manager with its store writing in the gate's transaction: `joined`, the
    /// transaction of a lock the caller holds (the store stays joined; the caller's
    /// [`InGate`] lets go of it after the commit), or else a lock taken here when the wiring
    /// has a gate, committed only if the open wrote anything (otherwise rolled back, so a
    /// rebuild that changes nothing does not move the decision epoch). Whatever an open
    /// appends to the publisher ledger (revocations it lacks, a ledger seeded for state from
    /// before ledgers) is so serialized with every other append.
    async fn open_gated(
        wiring: &PluginWiring,
        outside_gate: &Arc<std::sync::atomic::AtomicUsize>,
        joined: Option<Db>,
    ) -> Result<Current> {
        if joined.is_some() {
            return Self::open_current(wiring, outside_gate, joined, false).await;
        }
        let Some(gate) = &wiring.gate else {
            return Self::open_current(wiring, outside_gate, None, false).await;
        };
        let lock = gate.lock().await?;
        let current = Self::open_current(wiring, outside_gate, Some(lock.db()), false).await;
        let current = match current {
            Ok(current) => current,
            Err(error) => {
                drop(lock);
                return Err(error);
            }
        };
        let wrote = current.store.take_wrote();
        let committed = if wrote {
            lock.release().await
        } else {
            drop(lock);
            Ok(())
        };
        current.store.join(None);
        committed?;
        Ok(current)
    }

    async fn open_current(
        wiring: &PluginWiring,
        outside_gate: &Arc<std::sync::atomic::AtomicUsize>,
        joined: Option<Db>,
        without_writes: bool,
    ) -> Result<Current> {
        let store = Arc::new(
            PluginStateTable::new(wiring.db.clone())
                .counting_outside_gate(Arc::clone(outside_gate)),
        );
        store.join(joined);
        let services = PluginServices {
            runtime: Arc::clone(&wiring.runtime),
            host: Arc::clone(&wiring.host),
            hooks: Arc::clone(&wiring.hooks),
            permissions: Arc::clone(&wiring.permissions),
            state: Arc::clone(&store) as Arc<dyn PluginStateStore>,
        };
        let options = ManagerOptions {
            limits: Some(
                wiring
                    .limits
                    .unwrap_or_else(|| Limits::from_settings(&wiring.settings)),
            ),
            hook_policy: Some(Arc::clone(&wiring.hook_policy)),
            clock: wiring.clock.clone(),
            needs_its_ledger_key: wiring.needs_its_ledger_key,
        };
        let (anchors, key) = (anchors(&wiring.settings)?, ledger_key(&wiring.settings)?);
        let manager = if without_writes {
            PluginManager::open_without_writes(&wiring.settings, services, options, anchors, key)
                .await?
        } else {
            PluginManager::open_authenticated(&wiring.settings, services, options, anchors, key)
                .await?
        };
        Ok(Current {
            manager: Arc::new(manager),
            store,
        })
    }

    fn current(&self) -> Arc<Current> {
        Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Whether the publisher ledger is authenticated by a key kept outside the database
    /// (`plugins.ledger_key`). When it is not, whoever can write to the database can inject
    /// ledger entries (a pin, an exemption): the admin page and `corlith plugin list` say so.
    pub fn ledger_authenticated(&self) -> bool {
        self.manager().ledger_authenticated()
    }

    /// What was wrong with the publisher ledger at the start ([`PluginManager::ledger_problem`]).
    pub fn ledger_problem(&self) -> Option<String> {
        self.manager().ledger_problem().map(str::to_owned)
    }

    /// Whether the key the ledger was written with is missing
    /// ([`PluginManager::ledger_key_missing`]).
    pub fn ledger_key_missing(&self) -> bool {
        self.manager().ledger_key_missing()
    }

    /// The current manager (for calls this wrapper does not forward).
    pub fn manager(&self) -> Arc<PluginManager> {
        Arc::clone(&self.current().manager)
    }

    /// The revision of the state the current manager was built from (or last saved).
    pub fn revision(&self) -> i64 {
        self.current().store.seen()
    }

    /// Rebuild the manager if the stored state changed since it was loaded. Returns
    /// whether it was rebuilt.
    pub async fn refresh(&self) -> Result<bool> {
        let _guard = self.lifecycle.lock().await;
        self.refresh_locked(None).await
    }

    /// The request path's refresh (third review T17): never waits. At most once per
    /// [`REQUEST_CHECK_INTERVAL`], and only if no lifecycle operation (an install that
    /// compiles, a reload) holds the lock, it checks the stored revision; otherwise the
    /// request is served by the current manager, which the lifecycle operation or the
    /// background watch ([`crate::governance::plugins::spawn_watch`]) brings up to date.
    /// Forget every cached plugin decision if the shared decision epoch moved since this
    /// process last looked: a change committed on any instance (an authority change, a
    /// plugin change, an entity write) bumps it inside its own transaction
    /// ([`decision_epoch_bump`]), so the first request this process serves after that commit
    /// decides again. Called once per request where its principal is resolved; one
    /// single-row read, skipped while no plugin is installed. A failed read forgets too.
    pub async fn sync_decisions(&self) {
        if self.current().store.ids().is_empty() {
            return;
        }
        let epoch = match decision_epoch(&self.wiring.db).await {
            Ok(epoch) => epoch,
            Err(error) => {
                tracing::warn!(%error, "could not read the decision epoch; forgetting cached decisions");
                self.manager().invalidate_decisions(None);
                return;
            }
        };
        let seen = self
            .decision_epoch
            .swap(epoch, std::sync::atomic::Ordering::SeqCst);
        if seen != epoch {
            self.manager()
                .observe_decision_epoch(u64::try_from(epoch).unwrap_or_default());
        }
    }

    async fn refresh_if_due(&self) {
        {
            let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
            if checked.is_some_and(|at| at.elapsed() < REQUEST_CHECK_INTERVAL) {
                return;
            }
            *checked = Some(std::time::Instant::now());
        }
        let Ok(_guard) = self.lifecycle.try_lock() else {
            return;
        };
        if let Err(error) = self.refresh_without_waiting().await {
            tracing::warn!(%error, "could not check for plugin changes");
        }
    }

    /// The request path's rebuild: never waits for the authority gate. The manager is opened
    /// without writes; if its open needed to write (append to the ledger, save the state), it
    /// is dropped, and the rebuild is left to the background watch or the next lifecycle
    /// operation, which open under the gate.
    async fn refresh_without_waiting(&self) -> Result<()> {
        if stored_revision(&self.wiring.db).await? == self.current().store.seen() {
            return Ok(());
        }
        self.rebuild_with(Open::WithoutWrites).await
    }

    /// Hold the lifecycle lock (tests: a lifecycle operation that takes long).
    #[cfg(feature = "testing")]
    pub async fn hold_lifecycle(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.lifecycle.lock().await
    }

    /// Rebuild the manager if the stored state changed since it was loaded (`joined`: the
    /// transaction of the gate lock the caller holds, which the rebuild writes in; otherwise
    /// it takes the lock itself, see [`open_gated`](Self::open_gated)). Never call it while
    /// this process holds the gate's lock without passing that lock's transaction.
    async fn refresh_locked(&self, joined: Option<Db>) -> Result<bool> {
        let current = self.current();
        let stored = match &joined {
            Some(db) => stored_revision(db).await?,
            None => stored_revision(&self.wiring.db).await?,
        };
        if stored == current.store.seen() {
            return Ok(false);
        }
        self.rebuild_locked(joined).await?;
        Ok(true)
    }

    async fn rebuild_locked(&self, joined: Option<Db>) -> Result<()> {
        self.rebuild_with(Open::Gated(joined)).await
    }

    /// Open a new manager from the stored state and make it current, whatever the revision
    /// (see [`refresh_locked`](Self::refresh_locked) for a gated open).
    async fn rebuild_with(&self, open: Open) -> Result<()> {
        // The current manager's failed probations outlive it (ninth review Z3).
        self.note_failed_probations();
        let current = self.current();
        // The new manager registers its hooks *beside* the old ones; only then are the old
        // registrations removed (by identity), so a plugin's deny, restrict or validate
        // hook is never absent during a reload (it may briefly run twice, which can only
        // deny more). Old registrations are found from the ids the old state knew, not
        // its files: another process may have deleted those.
        let old: Vec<(Identifier, Vec<Arc<dyn HookHandler>>)> = current
            .store
            .ids()
            .into_iter()
            .map(|id| {
                let handlers = self.wiring.hooks.handlers_of(&provider_for(&id));
                (id, handlers)
            })
            .collect();
        // Loading the plugins is the deepest work there is, and any request may come to it: it
        // ends here for the compiler (`crate::boxed`).
        let (wiring, outside) = (&self.wiring, &self.outside_gate);
        let opening: crate::boxed::Boxed<'_, Result<Current>> = match open {
            Open::Gated(joined) => Box::pin(Self::open_gated(wiring, outside, joined)),
            Open::WithoutWrites => Box::pin(Self::open_current(wiring, outside, None, true)),
        };
        let opened = opening.await;
        // A manager opened without writes that needed one is dropped like a failed attempt;
        // the gated paths (the background watch, the next lifecycle operation) rebuild.
        let (opened, skipped) = match opened {
            Ok(next) if next.manager.open_skipped_writes() => {
                let fresh: Vec<Identifier> = next
                    .store
                    .ids()
                    .into_iter()
                    .filter(|id| !old.iter().any(|(known, _)| known == id))
                    .collect();
                drop(next);
                for id in fresh {
                    let provider = provider_for(&id);
                    self.wiring.hooks.remove_provider(&provider);
                    self.wiring.permissions.remove_provider(&provider);
                }
                (Err(None), true)
            }
            other => (other.map_err(Some), false),
        };
        let next = match opened {
            Ok(next) => next,
            Err(error) => {
                // The previous manager stays current (its revision is unchanged) and the
                // next check tries again; drop whatever the failed attempt registered.
                for (id, handlers) in &old {
                    let provider = provider_for(id);
                    let added: Vec<Arc<dyn HookHandler>> = self
                        .wiring
                        .hooks
                        .handlers_of(&provider)
                        .into_iter()
                        .filter(|handler| {
                            !handlers.iter().any(|kept| {
                                std::ptr::addr_eq(Arc::as_ptr(kept), Arc::as_ptr(handler))
                            })
                        })
                        .collect();
                    self.wiring.hooks.remove_handlers(&provider, &added);
                }
                return match error {
                    Some(error) => Err(error),
                    None if skipped => {
                        tracing::debug!(
                            "a plugin rebuild needs to write; left to the gated rebuild"
                        );
                        Ok(())
                    }
                    None => Ok(()),
                };
            }
        };
        let running: BTreeSet<Identifier> = next
            .manager
            .list()
            .await
            .map(|plugins| {
                plugins
                    .into_iter()
                    .filter(|plugin| plugin.active)
                    .map(|plugin| plugin.id)
                    .collect()
            })
            .unwrap_or_default();
        for (id, handlers) in &old {
            let provider = provider_for(id);
            self.wiring.hooks.remove_handlers(&provider, handlers);
            if !running.contains(id) {
                // Stopped elsewhere: its permissions go too (absent permissions deny).
                self.wiring.hooks.remove_provider(&provider);
                self.wiring.permissions.remove_provider(&provider);
            }
        }
        tracing::info!(
            revision = next.store.seen(),
            "plugin state changed elsewhere; plugins reloaded"
        );
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(next);
        Ok(())
    }

    /// Run a lifecycle change on the current manager with the plugin store writing in the
    /// authority gate's transaction `db` (only the gate calls this:
    /// [`crate::governance::plugins`]). Returns the outcome and a guard that keeps every
    /// other lifecycle change and reload out, and the store in the transaction, until the
    /// gate has committed: drop it after the commit. If the transaction rolls back, the
    /// stored revision is not the one this manager adopted, so the next check
    /// ([`refresh`](Self::refresh)) rebuilds it from what was stored.
    pub(crate) async fn in_gate<T, F, Fut>(&self, db: Db, operation: F) -> Result<(T, InGate<'_>)>
    where
        F: FnOnce(Arc<PluginManager>) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let lifecycle = self.lifecycle.lock().await;
        // What was written before is no part of this change ([`InGate::wrote`]).
        self.current().store.take_wrote();
        self.refresh_locked(Some(db.clone())).await?;
        let current = self.current();
        current.store.join(Some(db));
        let held = InGate {
            _lifecycle: lifecycle,
            store: Arc::clone(&current.store),
        };
        let value = operation(Arc::clone(&current.manager)).await?;
        Ok((value, held))
    }

    /// Reopen the manager from the stored state, whatever the revision (a ledger key adoption
    /// changes what the manager trusts without changing the plugin state), under the gate's
    /// lock taken here ([`open_gated`](Self::open_gated)).
    pub(crate) async fn rebuild(&self) -> Result<()> {
        let _guard = self.lifecycle.lock().await;
        self.rebuild_locked(None).await
    }

    /// [`rebuild`](Self::rebuild) in the authority gate's transaction `db` the caller holds
    /// (only the gate calls this). Whatever the open appends commits with the caller's change;
    /// drop the guard after the commit, as for [`in_gate`](Self::in_gate).
    pub(crate) async fn reopen_in_gate(&self, db: Db) -> Result<InGate<'_>> {
        let lifecycle = self.lifecycle.lock().await;
        self.rebuild_locked(Some(db.clone())).await?;
        let current = self.current();
        current.store.join(Some(db));
        Ok(InGate {
            _lifecycle: lifecycle,
            store: Arc::clone(&current.store),
        })
    }

    /// The consent screen for the candidate staged beside `id`'s running version.
    pub async fn review_candidate(&self, id: &Identifier) -> Result<PluginReview> {
        self.refresh().await?;
        self.manager().review_candidate(id).await
    }

    /// What an administrator must see before enabling `id` (the consent screen).
    pub async fn review(&self, id: &Identifier) -> Result<PluginReview> {
        self.refresh().await?;
        self.manager().review(id).await
    }

    /// The SBOM the active version of `id` carries, if any.
    pub async fn sbom(&self, id: &Identifier) -> Result<Option<Sbom>> {
        self.manager().sbom(id).await
    }

    /// The effective value of every declared setting of `id`.
    pub async fn config(&self, id: &Identifier) -> Result<BTreeMap<Identifier, Option<Value>>> {
        self.manager().config(id).await
    }

    /// One asset of the active version of an enabled plugin.
    /// The identities of the running package versions (cheap, no I/O): what the interface's
    /// package catalogues were read from, compared before reading them again.
    pub fn running_identities(&self) -> String {
        let manager = self.manager();
        self.current()
            .store
            .ids()
            .iter()
            .filter_map(|id| manager.running_identity(id))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The interface catalogues of every running package, `(package, language, source)`.
    pub async fn catalogues(&self) -> Vec<(String, String, String)> {
        let manager = self.manager();
        let mut catalogues = Vec::new();
        for id in self.current().store.ids() {
            match manager.running_catalogues(&id).await {
                Ok(found) => catalogues.extend(
                    found
                        .into_iter()
                        .map(|(language, source)| (id.as_str().to_owned(), language, source)),
                ),
                Err(error) => {
                    tracing::warn!(%error, package = %id, "a package's catalogues are not used")
                }
            }
        }
        catalogues
    }

    pub async fn asset(
        &self,
        id: &Identifier,
        version: &semver::Version,
        path: &str,
    ) -> Result<PluginAsset> {
        self.refresh_if_due().await;
        self.manager().asset(id, version, path).await
    }

    /// The installed plugins, running or not.
    pub(crate) fn ids(&self) -> BTreeSet<Identifier> {
        self.current().store.ids()
    }

    /// The installed plugins an administrator switched off. One that failed is not among them.
    pub(crate) fn switched_off(&self) -> BTreeSet<Identifier> {
        let current = self.current();
        let off = current.store.off_ids.lock();
        off.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Take the gate's lock with this process's plugin manager holding the stored plugin state
    /// (see [`crate::governance::plugins`]): no plugin changes while the lock is held, so what
    /// is read under it is what the change applies to.
    pub(crate) async fn lock_gate(
        &self,
        governance: &crate::governance::Governance,
    ) -> Result<crate::governance::GovernanceLock> {
        for _ in 0..4 {
            self.refresh().await?;
            let lock = governance.lock().await?;
            if stored_revision(&lock.db()).await? == self.revision() {
                return Ok(lock);
            }
        }
        Err(Error::conflict(crate::governance::said(stale_state())))
    }

    /// Refuse changing the subtype `entity_type.subtype` (`what`: renaming, deleting it) while a
    /// plugin, enabled or held, subscribes to hooks scoped to it by name (fifth review V2) or
    /// has a restriction hook for the whole entity type, which receives every subtype and may
    /// branch on the subtype name in its payload (sixth review W7). Either way the change would
    /// silently lift restrictions. A conflict naming the plugins and which kind of hook binds
    /// them; read it under the gate's lock ([`lock_gate`](Self::lock_gate)).
    ///
    /// Returns warnings for plugins that are installed but not running (disabled, awaiting
    /// review, or a staged candidate) and bind to the subtype by name or restrict the type at
    /// type level: the change goes ahead, and the gate records it against them
    /// ([`note_while_dormant`](Self::note_while_dormant)), so enabling or approving them
    /// afterwards needs it acknowledged. The warnings are also appended to the conflict, if
    /// there is one.
    pub(crate) async fn refuse_while_bound(
        &self,
        entity_type: &Identifier,
        subtype: &Identifier,
        what: &str,
    ) -> Result<Vec<String>> {
        let manager = self.manager();
        let by_name: Vec<_> = manager
            .subtype_subscribers(entity_type.as_str(), subtype.as_str())
            .await?
            .into_iter()
            .filter(|subscriber| !subscriber.hooks.is_empty())
            .collect();
        let type_level = manager.type_restrictors(entity_type.as_str()).await?;
        let waiting: Vec<String> = manager
            .subtype_bindings(entity_type.as_str(), subtype.as_str())
            .await?
            .into_iter()
            .filter(|binding| {
                matches!(
                    binding.state,
                    corlith_plugin::BindingState::Disabled | corlith_plugin::BindingState::Staged
                )
            })
            .map(|binding| {
                format!(
                    "plugin `{}` {} ({}) is bound to `{entity_type}.{subtype}` by name but is not \
                     running: the change is recorded against it, and enabling or approving it \
                     afterwards needs the change acknowledged",
                    binding.id,
                    binding.version,
                    binding.hooks.join(", ")
                )
            })
            .collect();
        let mut waiting = waiting;
        // Type-level restriction hooks of plugins not running receive every subtype too (sixth
        // review W7: they had no warning).
        for dormant in manager
            .dormant_restrictors(entity_type.as_str(), subtype.as_str())
            .await?
        {
            let type_level: Vec<&String> = dormant
                .restrictions
                .iter()
                .filter(|hook| hook.split('.').count() == 3)
                .collect();
            if type_level.is_empty() {
                continue;
            }
            waiting.push(format!(
                "plugin `{}` {} ({}) restricts every `{entity_type}` subtype at type level but is \
                 not running: the change is recorded against it, and enabling or approving it \
                 afterwards needs the change acknowledged",
                dormant.id,
                dormant.version,
                type_level
                    .iter()
                    .map(|hook| hook.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let mut named: Vec<String> = by_name
            .iter()
            .map(|subscriber| {
                format!(
                    "`{}` (hooks scoped to the subtype by name: {}{})",
                    subscriber.id,
                    subscriber.hooks.join(", "),
                    if subscriber.held { "; held" } else { "" }
                )
            })
            .collect();
        named.extend(type_level.iter().map(|restrictor| {
            format!(
                "`{}` (type-level restriction hooks for every `{entity_type}` subtype, which may \
                 branch on the subtype name: {}{})",
                restrictor.id,
                restrictor.restrictions.join(", "),
                if restrictor.held { "; held" } else { "" }
            )
        }));
        if named.is_empty() {
            return Ok(waiting);
        }
        let mut message = format!(
            "{what} the subtype `{entity_type}.{subtype}` is refused: plugins that restrict access \
             to it would silently stop applying: {}. Disable or uninstall them first.",
            named.join("; ")
        );
        for warning in &waiting {
            message.push_str(&format!(" Also: {warning}."));
        }
        Err(Error::conflict(message))
    }

    /// Record each of `changes` — `(entity type, subtype, what happened to it)`, such as
    /// "the subtype `content.page` was renamed to `content.sheet`" — against every installed plugin
    /// that is not running but would restrict that subtype once it runs
    /// ([`PluginManager::note_structure_change`]): enabling or approving it then lists the
    /// change among what it removes, for an administrator to acknowledge (sixth review W7). In
    /// the gate's transaction `db` the caller holds; drop the guard after the commit, as for
    /// [`in_gate`](Self::in_gate). Plugins in force are refused for by
    /// [`refuse_while_bound`](Self::refuse_while_bound) first.
    pub(crate) async fn note_while_dormant(
        &self,
        db: Db,
        changes: &[(Identifier, Identifier, String)],
    ) -> Result<InGate<'_>> {
        let changes = changes.to_vec();
        let ((), held) = self
            .in_gate(db, |manager| async move {
                for (entity_type, subtype, change) in &changes {
                    manager
                        .note_structure_change(entity_type.as_str(), subtype.as_str(), change)
                        .await?;
                }
                Ok(())
            })
            .await?;
        Ok(held)
    }

    /// Compile `package`'s component now, into the runtime's cache, so a later install of it
    /// under the authority gate's lock finds it compiled (fifth review V5). Best effort: a
    /// package that does not parse or compile is left for the install to refuse. Only for a
    /// package signed by a key the site trusts for its id (and not revoked) *and* pinned for
    /// the id (or rotated to from it): anything else the install refuses before it compiles,
    /// or compiles only after charging the signer's compile budget, which this must not
    /// bypass (sixth review W9: a trusted key that is not the pinned one compiled here
    /// without limit).
    pub(crate) async fn precompile_trusted(&self, package: &[u8], policy: &InstallPolicy) {
        let Ok(package) = Package::from_archive(package) else {
            return;
        };
        // A theme has no component to compile.
        if package.manifest.is_theme() {
            return;
        }
        let id = package.manifest.id.clone();
        let verification = package.verify(&policy.keys_for(&id));
        if verification.key().is_none() || policy.check(&id, &verification).is_err() {
            return;
        }
        if self.manager().compile_is_budgeted(&package, policy).await {
            return;
        }
        let runtime = Arc::clone(&self.wiring.runtime);
        let component = package.component().to_vec();
        // Off the async workers: compiling is seconds of CPU for a large component.
        match tokio::task::spawn_blocking(move || runtime.compile(&component)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::debug!(plugin = %id, %error, "precompiling a plugin package failed; the install will report it");
            }
            Err(error) => tracing::warn!(%error, "precompiling a plugin package was interrupted"),
        }
    }

    /// The key/value quota each plugin is held to.
    pub fn kv_limits(&self) -> KvLimits {
        self.wiring.kv_limits
    }

    /// The hook classification plugins are held to.
    pub fn hook_policy(&self) -> &Arc<HookPolicy> {
        &self.wiring.hook_policy
    }

    /// What disabling or uninstalling `id` removes, as the confirmation screen shows it
    /// ([`Removal`]): the version and consent digest the confirmation is bound to, and the
    /// restrictions itemised (empty unless the plugin is security-critical; a plugin that
    /// only declares itself so, or whose files cannot be read, gets one item saying so).
    pub async fn removal(&self, id: &Identifier) -> Result<Removal> {
        self.refresh().await?;
        self.removal_now(id).await
    }

    /// [`removal`](Self::removal) from the current manager, without checking for changes
    /// made elsewhere: what the gate reads under its lock ([`lock_gate`](Self::lock_gate)
    /// brought the manager up to date, and no plugin change can happen while it is held).
    pub(crate) async fn removal_now(&self, id: &Identifier) -> Result<Removal> {
        let manager = self.manager();
        let confirmation = manager.disable_confirmation(id).await?;
        let mut items = confirmation.restrictions.clone();
        if items.is_empty() {
            let installed = manager
                .list()
                .await?
                .into_iter()
                .find(|plugin| &plugin.id == id)
                .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
            let review = manager.review(id).await;
            let critical = installed.security_critical
                || review.as_ref().is_ok_and(|review| review.security_critical);
            if critical {
                items.push(match review {
                    Ok(_) => format!("{id} declares itself security-critical"),
                    Err(_) => format!("every restriction of {id} (its files cannot be read)"),
                });
            }
        }
        Ok(Removal {
            version: confirmation.version,
            consent_sha256: confirmation.consent_sha256,
            items,
        })
    }

    /// Check what an administrator confirmed before disabling or uninstalling `id` and
    /// turn it into what the plugin manager checks ([`DisableConfirmation`]). A
    /// security-critical plugin needs a confirmation naming exactly what it removes
    /// ([`Removal::items`]; errors are keyed `confirm_restrictions` and list them); the
    /// manager then refuses it unless the version and consent digest are still those shown
    /// (a confirmation given for another version never disables what runs now). `None` for
    /// a plugin that is not security-critical and was not given one.
    pub async fn check_removal(
        &self,
        id: &Identifier,
        confirmed: Option<&RemovalConfirmation>,
    ) -> Result<Option<DisableConfirmation>> {
        let removal = self.removal_now(id).await?;
        let wanted: BTreeSet<&str> = removal.items.iter().map(String::as_str).collect();
        let Some(confirmed) = confirmed else {
            if wanted.is_empty() {
                return Ok(None);
            }
            return Err(removal_required(id, &removal.items));
        };
        let given: BTreeSet<&str> = confirmed.restrictions.iter().map(String::as_str).collect();
        if wanted != given {
            return Err(removal_required(id, &removal.items));
        }
        let own = self.manager().disable_confirmation(id).await?;
        Ok(Some(DisableConfirmation {
            version: confirmed.version.clone(),
            consent_sha256: confirmed.consent_sha256.clone(),
            // The manager compares the restrictions it lists itself; a plugin that only
            // declares itself security-critical lists none.
            restrictions: if own.restrictions.is_empty() {
                Vec::new()
            } else {
                confirmed.restrictions.clone()
            },
        }))
    }

    /// The installed versions of `id` an administrator may run again by an itemised
    /// decision ([`recover_version`](corlith_plugin::PluginManager::recover_version)):
    /// empty unless the plugin is held and the key that signed its running version is
    /// revoked (the incident this recovery is for). Each with its recorded contents digest,
    /// the restrictions it has and the ones running it again would remove.
    pub async fn recoverable(&self, id: &Identifier) -> Result<Vec<Recoverable>> {
        self.refresh().await?;
        // The manager enforces the preconditions itself (held, signer refused), and computes
        // exactly what the decision will: this is its list, not a second computation.
        Ok(self
            .manager()
            .recoverable_versions(id)
            .await?
            .into_iter()
            .map(|version| Recoverable {
                signer_revoked: version.signer_refused.is_some(),
                current: version.current,
                version: version.version,
                contents_sha256: version.contents_sha256,
                restrictions: version.restrictions,
                removes: version.removes,
            })
            .collect())
    }

    /// The publication time (Unix seconds) the signature of the installed `version` of `id`
    /// — or, with `candidate`, of the version staged for review — carries (signature
    /// version 3), read from the files verified when they were installed or staged.
    pub async fn published_at(
        &self,
        id: &Identifier,
        version: &semver::Version,
        candidate: bool,
    ) -> Result<Option<u64>> {
        let base = self.wiring.settings.dir.join(id.as_str());
        let version = version.clone();
        tokio::task::spawn_blocking(move || {
            let mut dirs = Vec::new();
            if candidate && let Ok(entries) = std::fs::read_dir(&base) {
                let prefix = format!(".candidate-{version}-");
                dirs.extend(
                    entries
                        .flatten()
                        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
                        .map(|entry| entry.path()),
                );
            }
            dirs.push(base.join(version.to_string()));
            for dir in dirs.into_iter().filter(|dir| dir.is_dir()) {
                if let Ok(package) = Package::from_dir(&dir)
                    && package.manifest.version == version
                {
                    return package.published_at();
                }
            }
            None
        })
        .await
        .map_err(Error::internal)
    }

    /// The revoked publisher keys (lowercase hex) with their reasons: those of the
    /// publisher ledger and those recorded outside the database
    /// ([`outside_revocations`](Self::outside_revocations)).
    pub async fn revoked_keys(&self) -> Result<BTreeMap<String, String>> {
        self.refresh().await?;
        let mut keys = self.manager().revoked_keys().await;
        for (key, reason) in self.outside_revocations()? {
            keys.entry(key).or_insert(reason);
        }
        Ok(keys)
    }

    /// Revocations recorded outside the database, which no database change can lift:
    /// `plugins.revoked_keys` in the settings and the plugin directory's revocation file
    /// ([`REVOCATION_FILE`]).
    pub fn outside_revocations(&self) -> Result<BTreeMap<String, String>> {
        let mut keys = mirrored_revocations(&self.wiring.settings.dir)?;
        for key in &self.wiring.settings.revoked_keys {
            keys.entry(key.trim().to_ascii_lowercase())
                .or_insert_with(|| "revoked by the site's settings".to_owned());
        }
        Ok(keys)
    }

    /// The plugin directory.
    pub fn dir(&self) -> &Path {
        &self.wiring.settings.dir
    }

    /// Every installed plugin, as currently stored.
    pub async fn list(&self) -> Result<Vec<InstalledPlugin>> {
        self.refresh().await?;
        self.manager().list().await
    }

    /// Every installed version of a plugin, lowest first.
    pub async fn versions(&self, id: &Identifier) -> Result<Vec<InstalledVersion>> {
        self.refresh().await?;
        self.manager().versions(id).await
    }

    /// Enabled plugins that depend on `id` (what blocks disabling or uninstalling it).
    pub async fn enabled_dependents(&self, id: &Identifier) -> Result<Vec<Identifier>> {
        self.refresh().await?;
        self.manager().enabled_dependents(id).await
    }

    /// What administrators see of every installed plugin, ordered by id.
    pub async fn overview(&self) -> Result<Vec<PluginOverview>> {
        self.overview_of(None).await
    }

    /// The overview of the plugin `id` alone: only its files are read and checked.
    pub async fn overview_one(&self, id: &Identifier) -> Result<Option<PluginOverview>> {
        Ok(self.overview_of(Some(id)).await?.pop())
    }

    async fn overview_of(&self, only: Option<&Identifier>) -> Result<Vec<PluginOverview>> {
        let wanted = |id: &Identifier| only.is_none_or(|only| only == id);
        let plugins = self.list().await?;
        let manager = self.manager();
        // A separate store: loading it must not move the revision this process tracks.
        let mut state = PluginStateTable::new(self.wiring.db.clone()).peek().await?;
        state.plugins.retain(|id, _| wanted(id));
        let dir = self.wiring.settings.dir.clone();
        let integrity = tokio::task::spawn_blocking(move || check_files(&dir, &state))
            .await
            .map_err(Error::internal)?;
        let graph: BTreeMap<&Identifier, (&semver::Version, bool)> = plugins
            .iter()
            .map(|plugin| {
                (
                    &plugin.id,
                    (&plugin.version, plugin.status == PluginStatus::Enabled),
                )
            })
            .collect();
        let mut overview = Vec::with_capacity(plugins.len());
        for plugin in plugins.iter().filter(|plugin| wanted(&plugin.id)) {
            let integrity_of = |version: &semver::Version| {
                integrity
                    .get(&(plugin.id.clone(), version.clone()))
                    .copied()
                    .unwrap_or(Integrity::Missing)
            };
            let versions = manager
                .versions(&plugin.id)
                .await?
                .into_iter()
                .map(|version| {
                    let integrity = integrity_of(&version.version);
                    VersionOverview {
                        trust: TrustState::of(&version.verification, integrity),
                        integrity,
                        version,
                    }
                })
                .collect();
            let requires = plugin
                .manifest
                .dependencies
                .iter()
                .map(|(id, requirement)| {
                    let found = graph.get(id).copied();
                    let installed = found.map(|(version, _)| version.clone());
                    let enabled = found.is_some_and(|(_, enabled)| enabled);
                    Requirement {
                        id: id.clone(),
                        requirement: requirement.to_string(),
                        satisfied: enabled
                            && installed
                                .as_ref()
                                .is_some_and(|version| requirement.matches(version)),
                        installed,
                        enabled,
                    }
                })
                .collect();
            let integrity = integrity_of(&plugin.version);
            let values = manager.config(&plugin.id).await?;
            let settings = plugin
                .manifest
                .config
                .iter()
                .map(|(name, field)| Setting {
                    name: name.clone(),
                    title: field.title.clone(),
                    description: field.description.clone(),
                    required: field.required,
                    set: values.get(name).is_some_and(Option::is_some),
                    kind: setting_kind(&field.kind),
                    options: field.options.clone(),
                    value: match values.get(name).cloned().flatten() {
                        Some(_) if field.kind == ConfigType::Secret => {
                            Some(Value::String(corlith_entity::REDACTED.to_owned()))
                        }
                        value => value,
                    },
                })
                .collect();
            overview.push(PluginOverview {
                review: manager.review(&plugin.id).await?,
                candidate_review: match &plugin.candidate {
                    Some(_) => Some(manager.review_candidate(&plugin.id).await?),
                    None => None,
                },
                settings,
                // Unreadable when the files were modified (shown by `integrity`).
                sbom_components: match manager.sbom(&plugin.id).await {
                    Ok(sbom) => sbom.map(|sbom| sbom.components.len()),
                    Err(error) => {
                        tracing::warn!(plugin = %plugin.id, %error, "SBOM unreadable");
                        None
                    }
                },
                trust: TrustState::of(&plugin.verification, integrity),
                integrity,
                interface: plugin.manifest.api_version.clone(),
                deprecations: plugin.manifest.deprecations(),
                requires,
                dependents: manager.enabled_dependents(&plugin.id).await?,
                versions,
                plugin: plugin.clone(),
            });
        }
        Ok(overview)
    }

    /// The plugins whose running files are not what was installed. Reads and digests every file:
    /// slow with many plugins.
    pub async fn modified(&self) -> Result<Vec<Identifier>> {
        let mut state = PluginStateTable::new(self.wiring.db.clone()).peek().await?;
        state
            .plugins
            .values_mut()
            .for_each(|record| record.retained.clear());
        let dir = self.wiring.settings.dir.clone();
        let checked = tokio::task::spawn_blocking(move || check_files(&dir, &state))
            .await
            .map_err(Error::internal)?;
        let changed = checked
            .into_iter()
            .filter(|(_, integrity)| *integrity != Integrity::Intact);
        Ok(changed.map(|((id, _), _)| id).collect())
    }

    /// The titles of the settings `plugin` needs and has not: it does not start without them.
    pub async fn missing_settings(&self, plugin: &InstalledPlugin) -> Result<Vec<String>> {
        if !plugin.manifest.config.values().any(|field| field.required) {
            return Ok(Vec::new());
        }
        let values = self.manager().config(&plugin.id).await?;
        let missing = plugin.manifest.config.iter().filter(|(name, field)| {
            field.required && values.get(*name).is_none_or(Option::is_none)
        });
        Ok(missing.map(|(_, field)| field.title.clone()).collect())
    }

    pub async fn call_hook(&self, id: &Identifier, hook: &str, payload: Value) -> Result<Value> {
        self.manager().call_hook(id, hook, payload).await
    }

    /// Whether a route of the plugin's administration answers `request` and whoever asks may use
    /// it: known before its body is read.
    pub async fn admits(&self, id: &Identifier, request: &PluginRequest) -> Result<()> {
        self.refresh_if_due().await;
        self.manager().admits(id, request)
    }

    /// [`admits`](Self::admits) for the plugin's public routes.
    pub async fn admits_public(&self, id: &Identifier, request: &PluginRequest) -> Result<()> {
        self.refresh_if_due().await;
        self.manager().admits_public(id, request)
    }

    /// Route a request to a plugin, after picking up any change made elsewhere.
    pub async fn handle_request(
        &self,
        id: &Identifier,
        request: PluginRequest,
    ) -> Result<PluginResponse> {
        self.refresh_if_due().await;
        let manager = self.manager();
        match crate::plugin_visitors::current() {
            Some(handle) => {
                let admin = corlith_plugin::Audience::Admin;
                manager.handle_request_as(id, request, admin, handle).await
            }
            None => manager.handle_request(id, request).await,
        }
    }

    /// [`handle_request`](Self::handle_request) for the plugin's public routes
    /// ([`corlith_plugin::PluginManager::handle_public_request`]).
    pub async fn handle_public_request(
        &self,
        id: &Identifier,
        request: PluginRequest,
    ) -> Result<PluginResponse> {
        self.refresh_if_due().await;
        let manager = self.manager();
        crate::plugin_visitors::challenge::require(&manager, id, &request)?;
        match crate::plugin_visitors::current() {
            Some(handle) => {
                let public = corlith_plugin::Audience::Public;
                manager.handle_request_as(id, request, public, handle).await
            }
            None => manager.handle_public_request(id, request).await,
        }
    }

    /// Hand a call of another service to the plugin's webhook route
    /// ([`corlith_plugin::PluginManager::handle_webhook`]).
    pub async fn handle_webhook(
        &self,
        id: &Identifier,
        request: PluginRequest,
    ) -> Result<corlith_plugin::WebhookReply> {
        self.refresh_if_due().await;
        self.manager().handle_webhook(id, request).await
    }

    /// Deliver a notification kept for the plugin ([`crate::plugin_kept`]).
    pub(crate) async fn deliver_kept(
        &self,
        id: &Identifier,
        hook: &str,
        payload: Value,
    ) -> Result<()> {
        self.refresh_if_due().await;
        self.manager().deliver_kept(id, hook, payload).await
    }

    /// Run job `name` of the plugin ([`corlith_plugin::PluginManager::run_job`]).
    pub async fn run_job(&self, id: &Identifier, name: &str, payload: &Value) -> Result<()> {
        self.refresh_if_due().await;
        self.manager().run_job(id, name, payload).await
    }
}

/// How [`Plugins`] opens a manager to rebuild.
enum Open {
    /// Under the gate's lock: the caller's transaction, or a lock taken for the open.
    Gated(Option<Db>),
    /// Without writing anything, never waiting for the gate (the request path).
    WithoutWrites,
}

/// Held while a gated lifecycle change commits (see [`Plugins::in_gate`]).
pub(crate) struct InGate<'a> {
    _lifecycle: tokio::sync::MutexGuard<'a, ()>,
    store: Arc<PluginStateTable>,
}

impl InGate<'_> {
    /// Whether anything was written to the plugin state or the publisher ledger since
    /// [`Plugins::in_gate`] began.
    pub(crate) fn wrote(&self) -> bool {
        self.store.take_wrote()
    }
}

impl Drop for InGate<'_> {
    fn drop(&mut self) {
        self.store.join(None);
    }
}

/// The file in the plugin directory that mirrors every key revoked at run time, outside the
/// database (fourth review F6): one `<hex key>\t<reason>` line each, appended, never
/// rewritten. Not a plugin id, so it never collides with a plugin's files.
pub const REVOCATION_FILE: &str = ".revoked-keys";

/// The keys the revocation file of `dir` records, with their reasons (an absent file
/// records none; a malformed line is logged and skipped).
pub fn mirrored_revocations(dir: &Path) -> Result<BTreeMap<String, String>> {
    let text = match std::fs::read_to_string(dir.join(REVOCATION_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(Error::storage(format!("{REVOCATION_FILE}: {error}"))),
    };
    let mut keys = BTreeMap::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (key, reason) = line.split_once('\t').unwrap_or((line, "revoked"));
        let key = key.trim().to_ascii_lowercase();
        if is_key(&key) {
            keys.entry(key).or_insert_with(|| reason.trim().to_owned());
        } else {
            tracing::warn!(line, "malformed line in the revocation file skipped");
        }
    }
    Ok(keys)
}

/// Append `key` (with `reason`) to the revocation file of `dir`, creating both.
pub(crate) fn mirror_revocation(dir: &Path, key: &str, reason: &str) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(Error::storage)?;
    let reason: String = reason
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(REVOCATION_FILE))
        .map_err(Error::storage)?;
    writeln!(
        file,
        "{}\t{}",
        key.trim().to_ascii_lowercase(),
        reason.trim()
    )
    .and_then(|()| file.sync_all())
    .map_err(Error::storage)
}

/// The file in the plugin directory holding the publisher ledger's head as last exported
/// ([`PluginManager::ledger_head`]), outside the database: the ledger must still begin
/// with exactly those entries at the next start, or it counts as tampered with.
pub const LEDGER_HEAD_FILE: &str = ".ledger-head";

/// The file in the plugin directory with the ledger key a new site made for itself
/// ([`keep_ledger_key`]): hex digits, readable by the server's account only. It is outside the
/// database, which is all the key is for.
pub const LEDGER_KEY_FILE: &str = ".ledger-key";

/// The ledger key the plugin directory `dir` keeps, if it does. What is there but is no key
/// is an error ([`keep_ledger_key`] goes on without one) and never replaced: entries may depend on
/// what it was.
pub fn kept_ledger_key(dir: &Path) -> Result<Option<SecretText>> {
    let text = match std::fs::read_to_string(dir.join(LEDGER_KEY_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Error::storage(format!("{LEDGER_KEY_FILE}: {error}"))),
    };
    let text = text.trim();
    corlith_plugin::LedgerKey::from_hex(text).map_err(|_| {
        Error::config(format!(
            "{} holds no ledger key: restore it from a backup",
            dir.join(LEDGER_KEY_FILE).display()
        ))
    })?;
    Ok(Some(SecretText::new(text)))
}

/// Write a new ledger key to `dir`, whole or not at all, and never over another: of servers
/// that start at once with one directory, all use the key of the first.
fn make_ledger_key(dir: &Path) -> Result<Option<SecretText>> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(Error::storage)?;
    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    // Made with mode 0600.
    let mut file = tempfile::Builder::new()
        .prefix(".ledger-key-")
        .tempfile_in(dir)
        .map_err(Error::storage)?;
    writeln!(file, "{}", hex::encode(secret))
        .and_then(|()| file.as_file().sync_all())
        .map_err(Error::storage)?;
    match file.persist_noclobber(dir.join(LEDGER_KEY_FILE)) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(Error::storage(error.error)),
    }
    kept_ledger_key(dir)
}

/// Make a new ledger key in `dir`, for whoever has lost the one before
/// (`corlith plugin ledger-key generate --file`), or for a server without one that is given a
/// ledger nothing vouches for (`corlith restore`): only a server with a key asks about it. Refused while anything is there under its name.
/// The next start adopts it, or asks for a decision, as it does for a key in the settings.
pub fn replace_lost_ledger_key(dir: &Path) -> Result<PathBuf> {
    let file = dir.join(LEDGER_KEY_FILE);
    if std::fs::symlink_metadata(&file).is_ok() {
        return Err(Error::conflict(format!(
            "{} is there already. If it is damaged and you have no copy, move it away first",
            file.display()
        )));
    }
    make_ledger_key(dir)?;
    Ok(file)
}

/// `path` from the root, without `.` and `..`, whether it exists or not.
fn from_the_root(path: &Path) -> Option<PathBuf> {
    let mut whole = PathBuf::new();
    for part in std::path::absolute(path).ok()?.components() {
        match part {
            std::path::Component::ParentDir => {
                whole.pop();
            }
            part => whole.push(part),
        }
    }
    Some(whole)
}

/// Whether the plugin directory plainly lasts as long as what the site keeps: the SQLite
/// database lies in a folder above it, or all uploaded files are kept in the folder it is in. A
/// site whose database and files are both elsewhere may well run where local files are lost, or
/// on several servers that share none: a key made there would be gone, or another on each.
pub(crate) fn plugin_directory_lasts(settings: &corlith_core::Settings) -> bool {
    let Some(plugins) = from_the_root(&settings.plugins.dir) else {
        return false;
    };
    // The root of the disk is no site's own folder.
    let own = |folder: &Path| folder.parent().is_some() && plugins.starts_with(folder);
    if let Some(rest) = settings.database.url.trim().strip_prefix("sqlite:") {
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        let (file, _) = rest.split_once('?').unwrap_or((rest, ""));
        let database = from_the_root(Path::new(file));
        return !settings.database.is_memory_sqlite()
            && database.as_deref().and_then(Path::parent).is_some_and(own);
    }
    let local = |name: &str| {
        let backend = settings.media.get(name);
        backend.is_none_or(|backend| backend.as_str() == Some("local"))
    };
    let files = from_the_root(&settings.storage.files_dir);
    local("public_backend")
        && local("private_backend")
        && files.as_deref().and_then(Path::parent).is_some_and(own)
}

/// Without a `plugins.ledger_key` in the settings, use the one the plugin directory keeps; a
/// **new** site makes it first, where that directory plainly lasts ([`plugin_directory_lasts`]).
/// A damaged file is logged, stays, and counts as a lost one. New is a site without a ledger entry, a plugin record or an
/// exported ledger head: whatever was written before there was a key stays an operator's
/// decision, and production keeps refusing it (sixth review W10).
pub(crate) async fn keep_ledger_key(site: &mut corlith_core::Settings, db: &Db) -> Result<()> {
    let lasts = plugin_directory_lasts(site);
    let settings = &mut site.plugins;
    if settings.ledger_key.is_some() {
        return Ok(());
    }
    match kept_ledger_key(&settings.dir) {
        Ok(None) => {}
        Ok(key) => {
            settings.ledger_key = key;
            return Ok(());
        }
        Err(error) => {
            tracing::error!(%error, "the ledger key cannot be read; it is not replaced");
            return Ok(());
        }
    }
    if !lasts {
        return Ok(());
    }
    let store = PluginStateTable::new(db.clone());
    let written = store
        .ledger()
        .await?
        .is_some_and(|ledger| !ledger.is_empty())
        || !store.peek().await?.plugins.is_empty()
        || settings.dir.join(LEDGER_HEAD_FILE).exists();
    if written {
        return Ok(());
    }
    match make_ledger_key(&settings.dir) {
        Ok(key) => {
            tracing::info!(
                file = %settings.dir.join(LEDGER_KEY_FILE).display(),
                "made the key that protects the record of trusted plugin publishers; back it up"
            );
            settings.ledger_key = key;
            Ok(())
        }
        // A directory that cannot be written: as before there were kept keys.
        Err(error) => {
            tracing::warn!(%error, "could not keep a ledger key in the plugin directory");
            Ok(())
        }
    }
}

/// What the plugin manager is opened with from outside the database: every revocation
/// the settings and the revocation file record, and the exported ledger head.
/// The secret that authenticates the publisher ledger, from the settings (`None`: unset).
pub(crate) fn ledger_key(settings: &PluginSettings) -> Result<Option<corlith_plugin::LedgerKey>> {
    settings
        .ledger_key
        .as_ref()
        .map(|key| corlith_plugin::LedgerKey::from_hex(key.expose()))
        .transpose()
}

pub(crate) fn anchors(settings: &PluginSettings) -> Result<TrustAnchors> {
    let mut revoked_keys = mirrored_revocations(&settings.dir)?;
    for key in &settings.revoked_keys {
        revoked_keys
            .entry(key.trim().to_ascii_lowercase())
            .or_insert_with(|| "revoked by the site's settings".to_owned());
    }
    let ledger_head = match std::fs::read_to_string(settings.dir.join(LEDGER_HEAD_FILE)) {
        Ok(text) => Some(
            serde_json::from_str(&text)
                .map_err(|error| Error::config(format!("{LEDGER_HEAD_FILE}: {error}")))?,
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(Error::storage(format!("{LEDGER_HEAD_FILE}: {error}"))),
    };
    Ok(TrustAnchors {
        revoked_keys,
        ledger_head,
    })
}

/// Write the publisher ledger's current head to the plugin directory (after every gated
/// plugin change commits). Not while a ledger key adoption waits for the operator: the head
/// last exported is what the adoption vouches for without a decision, so exporting it then
/// would anchor the entries beyond it (possibly appended by whoever can write to the database)
/// and let the next start adopt them automatically (seventh review, found with X13).
pub(crate) async fn export_ledger_head(plugins: &Plugins) -> Result<()> {
    let manager = plugins.manager();
    if manager.ledger_adoption_pending() {
        return Ok(());
    }
    let Some(head) = manager.ledger_head().await? else {
        return Ok(());
    };
    let dir = plugins.dir();
    std::fs::create_dir_all(dir).map_err(Error::storage)?;
    let text = serde_json::to_string(&head).map_err(Error::internal)?;
    let partial = dir.join(format!("{LEDGER_HEAD_FILE}.partial"));
    std::fs::write(&partial, text).map_err(Error::storage)?;
    std::fs::rename(&partial, dir.join(LEDGER_HEAD_FILE)).map_err(Error::storage)
}

/// Whether `key` is a publisher key: 64 hex digits.
pub(crate) fn is_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Entity events the kernel fires with the usual typed scopes (`entity.<type>.<event>`,
/// `entity.<type>.<subtype>.<event>`), beyond the entity crate's own, with what a reply
/// may do. `access` is deny-wins: a reply `{"allowed": false}` or a failure denies.
/// `view_fields` is hide-wins the same way (`{"hidden": [field…]}`; a failure hides every
/// field). `present` and `prepare_form` alter what is about to be shown or offered, within
/// the bounds `corlith_display::replies` checks (see `crate::display`).
pub const KERNEL_ENTITY_EVENTS: &[(&str, Effect)] = &[
    ("access", Effect::Collect),
    (crate::display::VIEW_FIELDS_EVENT, Effect::Collect),
    (crate::display::PRESENT_EVENT, Effect::Alter),
    (crate::display::PREPARE_FORM_EVENT, Effect::Alter),
];

/// The hook classification of this site: the core rules, the kernel's own entity events,
/// the hooks of aliases, path resolution and menu links for each of `routed`, and every
/// module's name reserved as a namespace (no plugin can claim `<module>.*` as its own hooks).
/// `page.props` is classified by the core rules.
pub fn kernel_hook_policy<'a>(
    modules: impl IntoIterator<Item = &'a str>,
    routed: &crate::paths::RoutedTypes,
) -> Arc<HookPolicy> {
    let policy = HookPolicy::new();
    for (event, effect) in KERNEL_ENTITY_EVENTS {
        policy.register_entity_event(*event, *effect);
    }
    // Job lifecycle hooks carry job types, queues and producers: nothing plugins may see
    // yet (plugins cannot enqueue jobs).
    for hook in corlith_jobs::hooks::ALL {
        policy.refuse(hook, "job lifecycle hooks are not available to plugins");
    }
    // Every upload's scan (`corlith-media`): a veto. Each handler sees the original subject
    // (the content's digest, type and size: no account or file name), never another's
    // verdict, and a failure — busy, suspended, timeout, trap, denied — refuses the upload.
    policy.register(
        corlith_media::HOOK_SCAN,
        corlith_plugin::hook_policy::HookClass::new(
            corlith_plugin::hook_policy::Data::Open,
            Effect::Veto,
        ),
    );
    // Aliases, path resolution and menu links (`crate::paths`), typed per routed type: classes
    // and failure semantics are documented on each hook's function.
    for (hook, class) in crate::paths::hook_classes(routed) {
        policy.register(hook, class);
    }
    for namespace in ["corlith", "governance", "kernel", "job", "schedule"]
        .into_iter()
        .chain(crate::paths::HOOK_NAMESPACES)
        .chain(modules)
    {
        policy.reserve_namespace(namespace);
    }
    Arc::new(policy)
}

/// Directory of the verified compile cache inside the plugin directory (not a valid plugin
/// id, so it can never collide with a plugin's files).
pub const COMPILE_CACHE_DIR: &str = ".cache";

/// The process-wide runtime with the tamper-checked compile cache in
/// `<plugins_dir>/.cache` ([`Runtime::with_compile_cache`]). One engine per cache
/// directory per process: apps sharing a plugin directory share the runtime. The engine takes only
/// an absolute path, and `plugins.dir` is a relative one by default: relative to the working
/// directory, as everywhere else.
pub fn cached_runtime(plugins_dir: &Path) -> Result<Arc<Runtime>> {
    static RUNTIMES: OnceLock<Mutex<HashMap<PathBuf, Weak<Runtime>>>> = OnceLock::new();
    let dir = std::path::absolute(plugins_dir.join(COMPILE_CACHE_DIR)).map_err(Error::storage)?;
    let mut runtimes = RUNTIMES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    runtimes.retain(|_, runtime| runtime.strong_count() > 0);
    if let Some(runtime) = runtimes.get(&dir).and_then(Weak::upgrade) {
        return Ok(runtime);
    }
    let runtime = Arc::new(Runtime::with_compile_cache(&dir)?);
    runtimes.insert(dir, Arc::downgrade(&runtime));
    Ok(runtime)
}

/// Parse a plugin version typed by an administrator.
pub fn parse_version(version: &str) -> Result<semver::Version> {
    semver::Version::parse(version.trim()).map_err(|_| {
        Error::invalid(
            "version",
            msg!("kernel-plugins-not-a-version", version = version),
        )
    })
}

/// Whether an installed version's files are still those recorded at install.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Integrity {
    Intact,
    /// Changed on disk after installation: the plugin manager refuses to run them.
    Modified,
    /// Not on this server's disk (deleted, or installed by an instance that does not share
    /// the plugin directory).
    Missing,
}

/// One trust state for administrators, combining the package signature with the
/// [`Integrity`] of the installed files: locally modified files void the signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustState {
    Trusted,
    UntrustedKey,
    /// No signature (an invalid one is never installable and is shown the same way).
    Unsigned,
    /// The installed files are not those that were verified at install.
    Modified,
}

impl TrustState {
    pub fn of(verification: &Verification, integrity: Integrity) -> Self {
        if integrity != Integrity::Intact {
            return Self::Modified;
        }
        match verification {
            Verification::Trusted { .. } => Self::Trusted,
            Verification::UntrustedKey { .. } => Self::UntrustedKey,
            Verification::Unsigned | Verification::Invalid { .. } => Self::Unsigned,
        }
    }

    /// The contract value (`PluginInfo.trust`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::UntrustedKey => "untrusted_key",
            Self::Unsigned => "unsigned",
            Self::Modified => "modified",
        }
    }

    /// A short human description (command line).
    pub fn label(self) -> &'static str {
        match self {
            Self::Trusted => "signed by a trusted key",
            Self::UntrustedKey => "signed by an untrusted key",
            Self::Unsigned => "unsigned",
            Self::Modified => "LOCALLY MODIFIED (files changed since install; will not run)",
        }
    }
}

/// A dependency a plugin's manifest declares, and whether this site meets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Requirement {
    pub id: Identifier,
    /// The semver requirement, e.g. `^1.2`.
    pub requirement: String,
    /// The installed version of the dependency, if any.
    pub installed: Option<semver::Version>,
    pub enabled: bool,
    /// Installed, enabled and in range.
    pub satisfied: bool,
}

/// One installed version, with its trust state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionOverview {
    pub version: InstalledVersion,
    pub integrity: Integrity,
    pub trust: TrustState,
}

/// One declared setting of a plugin and whether it has a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Setting {
    pub name: Identifier,
    pub title: String,
    pub description: String,
    /// The plugin does not enable until it has a value.
    pub required: bool,
    /// Has a value (stored or default).
    pub set: bool,
    /// The declared type ([`setting_kind`]).
    pub kind: &'static str,
    /// What a `choice` chooses from; empty for every other type.
    pub options: Vec<String>,
    /// The value the plugin sees (stored, else the default);
    /// [`REDACTED`](corlith_entity::REDACTED) for a secret.
    pub value: Option<Value>,
}

/// Have exports and pages redact the secret settings of every installed plugin.
pub(crate) async fn mark_secret_settings(ctx: &crate::AppContext) -> Result<()> {
    let installed = ctx.plugins.manager().list().await?;
    crate::plugin_secrets::mark(&ctx.config, installed.iter().map(|plugin| &plugin.manifest));
    Ok(())
}

/// The name of a setting type, as manifests, forms and the admin contract spell it.
pub fn setting_kind(kind: &ConfigType) -> &'static str {
    match kind {
        ConfigType::String => "string",
        ConfigType::Integer => "integer",
        ConfigType::Number => "number",
        ConfigType::Boolean => "boolean",
        ConfigType::Secret => "secret",
        ConfigType::Choice => "choice",
        ConfigType::Text => "text",
        ConfigType::List => "list",
        ConfigType::Colour => "colour",
        ConfigType::Size => "size",
        ConfigType::Position => "position",
        ConfigType::Icon => "icon",
        ConfigType::RichText => "rich_text",
        ConfigType::Account => "account",
        ConfigType::Host => "host",
        ConfigType::Look => "look",
    }
}

/// A short, comparable fingerprint of a hex ed25519 public key: the first 16 bytes of
/// its SHA-256, in groups of four hex digits (`ab12:cd34:…`). Malformed keys are shown
/// as given.
pub fn key_fingerprint(key_hex: &str) -> String {
    use sha2::{Digest, Sha256};
    let Ok(bytes) = hex::decode(key_hex.trim()) else {
        return key_hex.to_owned();
    };
    let digest = hex::encode(&Sha256::digest(bytes)[..16]);
    digest
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(":")
}

/// What administrators see of one plugin (see [`Plugins::overview`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PluginOverview {
    pub plugin: InstalledPlugin,
    /// The consent screen: capabilities, hooks (with what each reveals and allows),
    /// routes, permissions, publisher change and the manifest digest consent binds to.
    pub review: PluginReview,
    /// The consent screen of the candidate staged beside the running version (see
    /// [`InstalledPlugin::candidate`]), when there is one.
    pub candidate_review: Option<PluginReview>,
    /// Declared settings.
    pub settings: Vec<Setting>,
    /// Components listed by the package's SBOM, when it carries one.
    pub sbom_components: Option<usize>,
    /// The active version's file integrity and resulting trust state.
    pub integrity: Integrity,
    pub trust: TrustState,
    /// The plugin interface version it was built against (`api_version`).
    pub interface: String,
    /// Notices such as the use of a deprecated interface version.
    pub deprecations: Vec<String>,
    pub requires: Vec<Requirement>,
    /// Enabled plugins depending on this one (they block disabling or uninstalling it).
    pub dependents: Vec<Identifier>,
    /// Every installed version, lowest first.
    pub versions: Vec<VersionOverview>,
}

/// The integrity of every installed version recorded in `state`.
fn check_files(
    dir: &Path,
    state: &PluginState,
) -> BTreeMap<(Identifier, semver::Version), Integrity> {
    let mut checked = BTreeMap::new();
    for record in state.plugins.values() {
        let versions = std::iter::once(Recorded {
            version: &record.version,
            manifest_sha256: &record.manifest_sha256,
            component_sha256: &record.component_sha256,
            contents_sha256: record.contents_sha256.as_deref(),
        })
        .chain(record.retained.iter().map(|retained| Recorded {
            version: &retained.version,
            manifest_sha256: &retained.manifest_sha256,
            component_sha256: &retained.component_sha256,
            contents_sha256: retained.contents_sha256.as_deref(),
        }));
        for recorded in versions {
            let version_dir = dir
                .join(record.id.as_str())
                .join(recorded.version.to_string());
            checked.insert(
                (record.id.clone(), recorded.version.clone()),
                integrity(&version_dir, &record.id, &recorded),
            );
        }
    }
    checked
}

/// The digests recorded at install for one version.
struct Recorded<'a> {
    version: &'a semver::Version,
    manifest_sha256: &'a str,
    component_sha256: &'a str,
    /// Everything the signature covers, assets included (absent in older records).
    contents_sha256: Option<&'a str>,
}

/// Compare the files in `version_dir` with the digests recorded at install.
fn integrity(version_dir: &Path, id: &Identifier, recorded: &Recorded<'_>) -> Integrity {
    if !version_dir.is_dir() {
        return Integrity::Missing;
    }
    match Package::from_dir(version_dir) {
        Ok(package) => {
            let (manifest_digest, component_digest) = package.digests();
            let contents_match = recorded
                .contents_sha256
                .is_none_or(|digest| package.contents_digest() == digest);
            if manifest_digest == recorded.manifest_sha256
                && component_digest == recorded.component_sha256
                && contents_match
                && &package.manifest.id == id
                && &package.manifest.version == recorded.version
            {
                Integrity::Intact
            } else {
                Integrity::Modified
            }
        }
        Err(_) => Integrity::Modified,
    }
}

/// The shared decision epoch: the counter in its own row (`decision_epoch`, fifth review V5),
/// never the gate's lock row. Every change a plugin decision may depend on moves it inside its
/// own transaction, as the *last* write before the commit: every authority change (accounts,
/// roles, grants, configuration imports, plugin lifecycle and settings, subtype definitions)
/// when the gate's lock is released, and every entity save, delete and revert just before it
/// commits ([`decision_epoch_bump`], fourth review F5). So no instance serves a decision
/// made before a change once the change has committed, and an entity write never waits for
/// the gate.
pub(crate) async fn decision_epoch(db: &Db) -> Result<i64> {
    let (epoch,): (i64,) = db
        .fetch_one(
            &Query::select()
                .column("epoch")
                .from("decision_epoch")
                .and_where(Expr::col("id").eq(1))
                .to_owned(),
        )
        .await?;
    Ok(epoch)
}

/// The statement that moves the shared decision epoch (see [`decision_epoch`]); entity
/// writes run it just before they commit.
pub(crate) fn decision_epoch_bump() -> corlith_db::sea_query::UpdateStatement {
    Query::update()
        .table("decision_epoch")
        .value("epoch", Expr::col("epoch").add(1))
        .and_where(Expr::col("id").eq(1))
        .to_owned()
}

/// Forget this process's cached plugin decisions at once after a local change (other
/// instances follow the shared epoch on their next request). Handlers hold the plugins
/// weakly (no reference cycle through the bus).
pub(crate) fn invalidate_decisions_on_changes(ctx: &crate::AppContext) {
    let plugins = Arc::downgrade(&ctx.plugins);
    ctx.governance.on_commit(Arc::new(move || {
        if let Some(plugins) = plugins.upgrade() {
            plugins.manager().invalidate_decisions(None);
        }
    }));
    // Every decision is forgotten, not only those about the saved type: a plugin's verdict
    // on one entity may depend on entities of another type it can read (a membership).
    for hook in [
        "entity.saved",
        "entity.deleted",
        "subtype.created",
        "subtype.updated",
        "subtype.deleted",
        "subtype.renamed",
    ] {
        let plugins = Arc::downgrade(&ctx.plugins);
        ctx.hooks.register(
            hook,
            "kernel",
            HookBus::DEFAULT_PRIORITY,
            corlith_core::handler_fn(move |payload: Value| {
                let plugins = plugins.clone();
                async move {
                    if let Some(plugins) = plugins.upgrade() {
                        plugins.manager().invalidate_decisions(None);
                    }
                    Ok(payload)
                }
            }),
        );
    }
}

/// What disabling or uninstalling a plugin removes, as the confirmation shows it
/// ([`Plugins::removal`]): bound to the version and consent digest it describes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Removal {
    pub version: semver::Version,
    /// The consent digest of that version (its contents and signer).
    pub consent_sha256: String,
    /// The restrictions removed, itemised (empty: the plugin is not security-critical).
    pub items: Vec<String>,
}

/// What an administrator confirmed before disabling or uninstalling a plugin: the version
/// and consent digest of the [`Removal`] shown and every item of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalConfirmation {
    pub version: semver::Version,
    pub consent_sha256: String,
    pub restrictions: Vec<String>,
}

impl From<&Removal> for RemovalConfirmation {
    /// Confirming everything shown (the command line's and the tests' shortcut).
    fn from(removal: &Removal) -> Self {
        Self {
            version: removal.version.clone(),
            consent_sha256: removal.consent_sha256.clone(),
            restrictions: removal.items.clone(),
        }
    }
}

/// The refusal of a removal that was not confirmed item for item.
fn removal_required(id: &Identifier, items: &[String]) -> Error {
    Error::invalid(
        REMOVAL_FIELD,
        if items.is_empty() {
            msg!("kernel-plugins-confirm-nothing", id = id.as_str())
        } else {
            msg!(
                "kernel-plugins-confirm-each",
                id = id.as_str(),
                restrictions = items.join("; ")
            )
        },
    )
}

/// An installed version a held plugin may be recovered to ([`Plugins::recoverable`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recoverable {
    pub version: semver::Version,
    /// The digest recorded at install; the decision names it.
    pub contents_sha256: String,
    /// The version that runs (held) now.
    pub current: bool,
    /// Its own signer is revoked too.
    pub signer_revoked: bool,
    /// The restrictions it has.
    pub restrictions: Vec<String>,
    /// The restrictions running it would remove: the decision must list exactly these.
    pub removes: Vec<String>,
}

/// `plugins.release_age` as the plugin crate's policy (`None`: no soak period at all).
pub fn release_age_policy(settings: &PluginSettings) -> Option<ReleaseAgePolicy> {
    use corlith_core::settings::UndatedReleaseSetting;
    let age = &settings.release_age;
    let hours = |hours: u64| Duration::from_secs(hours.saturating_mul(3_600));
    let overrides: BTreeMap<Identifier, Duration> = age
        .overrides
        .iter()
        .filter_map(|(id, value)| Some((Identifier::new(id.as_str()).ok()?, hours(*value))))
        .collect();
    if age.minimum_hours == 0 && overrides.values().all(Duration::is_zero) {
        return None;
    }
    Some(ReleaseAgePolicy {
        minimum: hours(age.minimum_hours),
        undated: match age.undated {
            UndatedReleaseSetting::SoakFromArrival => UndatedRelease::SoakFromArrival,
            UndatedReleaseSetting::Review => UndatedRelease::Review,
            UndatedReleaseSetting::Allow => UndatedRelease::Allow,
        },
        overrides,
        registry_keys: age.registry_keys.clone(),
        now: None,
    })
}

/// The install gate the `plugins.install_gate` setting names (`None`: `auto`, every
/// upgrade at once; the default is `stage_security_critical`). It only ever makes an
/// upgrade stricter: a package that needs review is
/// staged whatever the gate answers.
pub fn install_gate(setting: InstallGateSetting) -> Option<InstallGateRef> {
    match setting {
        InstallGateSetting::Auto => None,
        InstallGateSetting::StageSecurityCritical => {
            Some(InstallGateRef(Arc::new(StagingGate { all: false })))
        }
        InstallGateSetting::StageAll => Some(InstallGateRef(Arc::new(StagingGate { all: true }))),
    }
}

/// Stages upgrades (every one, or those of security-critical plugins) for review.
struct StagingGate {
    all: bool,
}

impl InstallGate for StagingGate {
    fn decide(&self, review: &InstallReview) -> InstallDecision {
        if review.upgrade && (self.all || review.security_critical) {
            InstallDecision::Stage
        } else {
            InstallDecision::Auto
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Servers that start at once with one plugin directory, and one that was stopped while it
    /// wrote, end with one key: made exclusively, and what is there is read.
    #[test]
    fn servers_that_start_at_once_keep_one_ledger_key() {
        let dir = tempfile::tempdir().expect("dir");
        // Left by a server that was stopped before its key was whole.
        std::fs::write(dir.path().join(".ledger-key-stopped"), "0707").expect("written");
        let ready = std::sync::Barrier::new(16);
        let keys: BTreeSet<String> = std::thread::scope(|scope| {
            let servers: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        ready.wait();
                        let key = make_ledger_key(dir.path()).expect("made").expect("there");
                        key.expose().to_owned()
                    })
                })
                .collect();
            servers
                .into_iter()
                .map(|server| server.join().expect("ends"))
                .collect()
        });
        assert_eq!(keys.len(), 1, "every server uses the same key");
        let kept = kept_ledger_key(dir.path()).expect("reads").expect("there");
        assert!(keys.contains(kept.expose()));
    }

    #[test]
    fn a_key_is_made_only_where_the_plugin_directory_plainly_lasts() {
        let postgres = "postgres://db/corlith";
        for (database, plugins, files, expected) in [
            (
                "sqlite://storage/corlith.db",
                "storage/plugins",
                "x/y",
                true,
            ),
            (
                "sqlite:///srv/a/c.db?mode=rwc",
                "/srv/a/plugins",
                "/x/y",
                true,
            ),
            ("sqlite:///srv/a/c.db", "/tmp/plugins", "/x/y", false),
            ("sqlite:///srv/a/c.db", "/srv/a/../b/plugins", "/x/y", false),
            ("sqlite:///c.db", "/tmp/plugins", "/x/y", false),
            ("sqlite::memory:", "storage/plugins", "storage/files", false),
            (postgres, "/app/storage/plugins", "/app/storage/files", true),
            (postgres, "/tmp/plugins", "/app/storage/files", false),
            (postgres, "/plugins", "/files", false),
        ] {
            let mut settings = corlith_core::Settings::default();
            settings.database.url = database.into();
            settings.plugins.dir = plugins.into();
            settings.storage.files_dir = files.into();
            let lasts = plugin_directory_lasts(&settings);
            assert_eq!(lasts, expected, "{database} {plugins} {files}");
            // Files in a bucket say nothing about this folder.
            let bucket = serde_json::json!({ "public_backend": "s3" });
            settings.media = serde_json::from_value(bucket).expect("a section");
            let sqlite = database.starts_with("sqlite");
            assert_eq!(plugin_directory_lasts(&settings), expected && sqlite);
        }
    }

    #[test]
    fn a_lost_key_is_replaced_by_hand_and_nothing_is_overwritten() {
        let dir = tempfile::tempdir().expect("dir");
        let file = replace_lost_ledger_key(dir.path()).expect("made");
        let made = std::fs::read_to_string(&file).expect("reads");
        assert!(replace_lost_ledger_key(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(&file).expect("reads"), made);
        std::fs::write(&file, "half").expect("written");
        assert!(replace_lost_ledger_key(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(&file).expect("reads"), "half");
    }

    /// What a damaged file holds may be most of a key: it is not repeated.
    #[test]
    fn a_damaged_ledger_key_is_not_told() {
        let dir = tempfile::tempdir().expect("dir");
        let most = "07".repeat(31);
        std::fs::write(dir.path().join(LEDGER_KEY_FILE), &most).expect("written");
        let error = kept_ledger_key(dir.path()).expect_err("no key").to_string();
        assert!(!error.contains("0707"), "{error}");
        assert!(error.contains("restore it from a backup"), "{error}");
    }

    #[test]
    fn trust_state_combines_signature_and_integrity() {
        let trusted = Verification::Trusted { key: "k".into() };
        assert_eq!(
            TrustState::of(&trusted, Integrity::Intact),
            TrustState::Trusted
        );
        for integrity in [Integrity::Modified, Integrity::Missing] {
            assert_eq!(TrustState::of(&trusted, integrity), TrustState::Modified);
        }
        assert_eq!(
            TrustState::of(
                &Verification::UntrustedKey { key: "k".into() },
                Integrity::Intact
            ),
            TrustState::UntrustedKey
        );
        for verification in [
            Verification::Unsigned,
            Verification::Invalid { reason: "x".into() },
        ] {
            assert_eq!(
                TrustState::of(&verification, Integrity::Intact),
                TrustState::Unsigned
            );
        }
        let all = [
            TrustState::Trusted,
            TrustState::UntrustedKey,
            TrustState::Unsigned,
            TrustState::Modified,
        ];
        for state in all {
            assert_eq!(
                serde_json::to_value(state).expect("json"),
                Value::String(state.as_str().to_owned())
            );
            assert!(!state.label().is_empty());
        }
        assert_eq!(
            serde_json::to_value(Integrity::Missing).expect("json"),
            "missing"
        );
    }

    #[test]
    fn fingerprints_are_short_and_stable() {
        let key = "11".repeat(32);
        let fingerprint = key_fingerprint(&key);
        assert_eq!(fingerprint.len(), 39);
        assert_eq!(fingerprint.matches(':').count(), 7);
        assert_eq!(fingerprint, key_fingerprint(&format!(" {key} ")));
        assert_ne!(fingerprint, key_fingerprint(&"22".repeat(32)));
        assert_eq!(key_fingerprint("not hex"), "not hex");
    }

    #[test]
    fn versions_are_parsed_or_refused() {
        assert_eq!(
            parse_version(" 1.2.3 ").expect("valid"),
            semver::Version::new(1, 2, 3)
        );
        assert!(matches!(
            parse_version("one"),
            Err(Error::Validation(errors)) if !errors.get("version").is_empty()
        ));
    }

    #[test]
    fn missing_or_unreadable_files_are_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = Identifier::new("hello").expect("id");
        let version = semver::Version::new(0, 1, 0);
        let recorded = Recorded {
            version: &version,
            manifest_sha256: "a",
            component_sha256: "b",
            contents_sha256: None,
        };
        assert_eq!(
            integrity(&dir.path().join("absent"), &id, &recorded),
            Integrity::Missing
        );
        // A directory without a package is not what was installed.
        assert_eq!(integrity(dir.path(), &id, &recorded), Integrity::Modified);
    }

    #[test]
    fn runtimes_are_shared_per_cache_directory() {
        let one = tempfile::tempdir().expect("tempdir");
        let two = tempfile::tempdir().expect("tempdir");
        let first = cached_runtime(one.path()).expect("runtime");
        let again = cached_runtime(one.path()).expect("runtime");
        assert!(Arc::ptr_eq(&first, &again));
        let other = cached_runtime(two.path()).expect("runtime");
        assert!(!Arc::ptr_eq(&first, &other));
        assert!(first.compile_cache_stats().is_some());
        assert!(one.path().join(COMPILE_CACHE_DIR).is_dir());
    }

    /// Beside the fifty-eighth review: `plugins.dir` is `storage/plugins` by default, below the
    /// working directory, and the first command in a new one was refused.
    #[test]
    fn a_relative_plugin_directory_is_taken() {
        let here = std::env::current_dir().expect("a working directory");
        let dir = tempfile::tempdir_in(&here).expect("tempdir");
        let relative = dir.path().strip_prefix(&here).expect("below it");
        assert!(relative.is_relative());
        let first = cached_runtime(relative).expect("runtime");
        assert!(dir.path().join(COMPILE_CACHE_DIR).is_dir());
        let same = cached_runtime(dir.path()).expect("runtime");
        assert!(Arc::ptr_eq(&first, &same), "one directory, one runtime");
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    fn review(upgrade: bool, security_critical: bool) -> InstallReview {
        InstallReview {
            id: Identifier::new("p").expect("id"),
            version: semver::Version::new(2, 0, 0),
            upgrade,
            security_critical,
            publisher: None,
            pinned_publisher: None,
            publisher_change: false,
            added_capabilities: Vec::new(),
            reasons: Vec::new(),
            suspends: Vec::new(),
        }
    }

    #[test]
    fn each_install_gate_setting_decides_as_documented() {
        assert!(
            install_gate(InstallGateSetting::Auto).is_none(),
            "today's behaviour"
        );
        let critical = install_gate(InstallGateSetting::StageSecurityCritical).expect("gate");
        assert_eq!(
            critical.0.decide(&review(true, true)),
            InstallDecision::Stage
        );
        assert_eq!(
            critical.0.decide(&review(true, false)),
            InstallDecision::Auto
        );
        assert_eq!(
            critical.0.decide(&review(false, true)),
            InstallDecision::Auto
        );
        let all = install_gate(InstallGateSetting::StageAll).expect("gate");
        assert_eq!(all.0.decide(&review(true, false)), InstallDecision::Stage);
        assert_eq!(all.0.decide(&review(false, false)), InstallDecision::Auto);
    }
}

#[cfg(test)]
mod release_age_tests {
    use super::*;
    use corlith_core::settings::{ReleaseAgeSettings, UndatedReleaseSetting};

    fn settings(age: ReleaseAgeSettings) -> PluginSettings {
        PluginSettings {
            release_age: age,
            ..PluginSettings::default()
        }
    }

    #[test]
    fn the_settings_map_onto_the_plugin_crates_policy() {
        let default = release_age_policy(&PluginSettings::default()).expect("24 hours by default");
        assert_eq!(default.minimum, Duration::from_secs(24 * 3_600));
        assert_eq!(default.undated, UndatedRelease::SoakFromArrival);
        assert!(default.overrides.is_empty() && default.registry_keys.is_empty());
        assert_eq!(default.now, None);

        let key = "ab".repeat(32);
        let policy = release_age_policy(&settings(ReleaseAgeSettings {
            minimum_hours: 48,
            undated: UndatedReleaseSetting::Review,
            overrides: [("fast".to_owned(), 0), ("slow".to_owned(), 72)].into(),
            registry_keys: vec![key.clone()],
        }))
        .expect("a policy");
        assert_eq!(policy.minimum, Duration::from_secs(48 * 3_600));
        assert_eq!(policy.undated, UndatedRelease::Review);
        assert_eq!(
            policy.overrides[&Identifier::new("slow").expect("id")],
            Duration::from_secs(72 * 3_600)
        );
        assert_eq!(
            policy.overrides[&Identifier::new("fast").expect("id")],
            Duration::ZERO
        );
        assert_eq!(policy.registry_keys, [key]);
        let allow = release_age_policy(&settings(ReleaseAgeSettings {
            undated: UndatedReleaseSetting::Allow,
            ..ReleaseAgeSettings::default()
        }))
        .expect("a policy");
        assert_eq!(allow.undated, UndatedRelease::Allow);
    }

    #[test]
    fn no_soak_period_means_no_policy() {
        let off = ReleaseAgeSettings {
            minimum_hours: 0,
            ..ReleaseAgeSettings::default()
        };
        assert!(release_age_policy(&settings(off.clone())).is_none());
        // A per-plugin age keeps the policy alive even with the site-wide one off.
        let some = ReleaseAgeSettings {
            overrides: [("slow".to_owned(), 5)].into(),
            ..off
        };
        let policy = release_age_policy(&settings(some)).expect("a policy");
        assert!(policy.minimum.is_zero());
    }
}
