//! The application's background jobs: one [`corlith_jobs::Jobs`] system, owned by the kernel,
//! with its workers, its schedules and the producers minted for the modules.
//!
//! # What the kernel does with `corlith-jobs`
//!
//! * **One system per application**, built from `[jobs]` ([`config_from`]) on a database
//!   handle that cannot write the authority tables, with the hook bus attached (the
//!   `job.*` and `schedule.fired` lifecycle hooks; the plugin hook policy refuses them,
//!   see [`crate::plugins::kernel_hook_policy`]). Its schema is applied through the
//!   normal module-migration path ([`JobsModule`]), on every backend.
//! * **The [`ProducerMint`](corlith_jobs::ProducerMint) never leaves the kernel.** It is
//!   used once, while the application is assembled, to mint one producer per module that
//!   declared job types — granted exactly those types and their queues — and the kernel's
//!   own; afterwards it only mints the producers of plugins
//!   ([`JobSystem::package_producer`]). Each module is handed its own producer while the application is
//!   assembled ([`Module::job_producer`](crate::Module::job_producer)); nothing on the shared
//!   context looks one up by name, so no holder of the context reaches the kernel's or another
//!   module's. Plugins and the admin are handed none: the host enqueues a plugin's jobs for it.
//! * **Modules declare** job types with handlers and recurring schedules through the
//!   [`Registrar`](crate::Registrar); the kernel registers them when the application is
//!   built. A handler receives the job, its [`JobContext`] (which says when to stop:
//!   [`JobContext::is_cancelled`], [`JobContext::cancelled`]) and the [`AppContext`]
//!   (held weakly between runs, so the jobs system inside the services is no cycle).
//! * **The kernel's own periodic work** is registered the same way, under the producer
//!   `kernel` ([`SCHEDULES`]).
//! * **Workers** ([`JobSystem::start_worker`]) serve the configured queues and run the
//!   scheduler; `corlith serve` starts them and shuts them down gracefully, `corlith jobs
//!   work` runs them alone.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use corlith_core::settings::JobsSettings;
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Order, Query};
use corlith_db::{Db, Timestamp, Tx};
use corlith_jobs::{
    Grants, Jobs, JobsConfig, ProducerMint, QueueConfig, Quota, Retention, Schedule, Worker,
    WorkerConfig,
};
use serde::{Deserialize, Serialize};

pub use corlith_jobs::{
    AttemptOutcome, CancelOutcome, DEFAULT_QUEUE, DueReport, Enqueued, Every, Job, JobAttempt,
    JobContext, JobCount, JobError, JobFilter, JobInfo, JobState, MetricsSnapshot, MissedRuns,
    NewJob, PausedQueue, Producer, Purge, ShutdownReport,
};

use crate::context::{AppContext, WeakContext};
use crate::module::Module;

/// The producer of the kernel's own jobs.
pub const KERNEL_PRODUCER: &str = crate::module::KERNEL_PROVIDER;
/// The module whose migrations create the jobs tables.
pub const JOBS_MODULE: &str = corlith_jobs::PROVIDER;

/// The kernel's recurring work: `(schedule name, what it does, how often)`. The
/// period of plugin maintenance comes from `jobs.maintenance_interval_secs`.
pub const SCHEDULES: [(&str, &str, &str); 5] = [
    (
        SessionCleanup::TYPE,
        "delete expired sessions",
        "every hour",
    ),
    (
        PluginMaintenance::TYPE,
        "activate releases that finished their soak period and record failed probations",
        "every `jobs.maintenance_interval_secs`",
    ),
    (
        CachePrune::TYPE,
        "delete expired cache entries and compact old invalidations",
        "every hour",
    ),
    (
        JobsPrune::TYPE,
        "delete finished jobs past their retention",
        "every hour",
    ),
    (
        MailPrune::TYPE,
        "delete stale mail rate counters and delivery records, and unconfirmed sign-ups that are over",
        "every hour",
    ),
];

/// The queues nobody may pause. Password resets, sign-ups and what accounts are told of their own
/// security wait in the first two; in the third, what plugins are told of items and accounts that
/// were deleted, which is given up after a while. What must not wait in the other queues runs on
/// while they are paused ([`Job::WAITS_WHILE_PAUSED`]).
pub const NEVER_PAUSED: [&str; 3] = [
    corlith_mail::QUEUE,
    corlith_mail::RESET_QUEUE,
    crate::plugin_kept::QUEUE,
];

/// How long the mail module's rate counters are kept at least (the mailer keeps every counter
/// whose window has not ended, however long `mail.admission_window_secs` is: eighth review Y6).
const MAIL_COUNTER_RETENTION: Duration = Duration::from_secs(24 * 3600);
/// How long a delivery record is kept: longer than any job that could send it again is.
const MAIL_DELIVERY_RETENTION: Duration = Duration::from_secs(30 * 24 * 3600);

/// How often the hourly schedules fire.
const HOURLY: Duration = Duration::from_secs(3600);

/// The `jobs` tables, applied like any module's schema.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobsModule;

impl Module for JobsModule {
    fn name(&self) -> &'static str {
        JOBS_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        corlith_jobs::SCHEMA
    }
}

/// `[jobs]` as the crate's configuration.
pub fn config_from(settings: &JobsSettings) -> JobsConfig {
    let defaults = JobsConfig::default();
    JobsConfig {
        max_attempts: settings.max_attempts,
        timeout: Duration::from_secs(settings.timeout_secs),
        max_payload_bytes: settings.max_payload_bytes,
        package_quota: Quota {
            max_pending: settings.quotas.package_max_pending,
            max_payload_bytes: settings.quotas.package_max_payload_bytes,
            ..defaults.package_quota
        },
        module_quota: Quota {
            max_pending: settings.quotas.module_max_pending,
            ..Quota::MODULE
        },
        shared_queues: vec![crate::plugin_kept::QUEUE.to_owned()],
        never_paused: NEVER_PAUSED.map(str::to_owned).to_vec(),
        ..defaults
    }
}

/// How long finished jobs are kept.
pub fn retention_from(settings: &JobsSettings) -> Retention {
    let retention = &settings.retention;
    Retention {
        succeeded: Duration::from_secs(retention.succeeded_hours.saturating_mul(3600)),
        dead: Duration::from_secs(retention.dead_days.saturating_mul(24 * 3600)),
        cancelled: Duration::from_secs(retention.cancelled_hours.saturating_mul(3600)),
        max_succeeded_per_type: retention.max_succeeded_per_type,
    }
}

/// How a worker of this process runs: the queues of `[jobs.queues]`, the scheduler, the
/// recovery of expired leases. Finished jobs are pruned by the `kernel.jobs_prune`
/// schedule, not by the worker's own timer.
pub fn worker_config_from(settings: &JobsSettings) -> WorkerConfig {
    WorkerConfig {
        id: None,
        queues: settings
            .queues
            .iter()
            .map(|(name, concurrency)| QueueConfig::new(name.clone(), *concurrency))
            .collect(),
        poll_interval: Duration::from_millis(settings.poll_interval_ms),
        lease: Duration::from_secs(settings.lease_secs),
        heartbeat: Duration::from_secs(settings.heartbeat_secs),
        recovery_interval: Duration::from_secs(settings.recovery_interval_secs),
        schedule_interval: Some(Duration::from_secs(settings.schedule_interval_secs)),
        prune_interval: None,
        retention: retention_from(settings),
        shutdown_grace: Duration::from_secs(settings.shutdown_grace_secs),
    }
}

/// What a module declared: job types with their handlers, and schedules. Built through
/// the [`Registrar`](crate::Registrar); applied by the kernel when the application is
/// assembled.
#[derive(Default)]
pub struct JobDeclarations {
    types: Vec<TypeDeclaration>,
    schedules: Vec<ScheduleDeclaration>,
}

/// Registers a declared handler on the jobs system, given the application (weakly).
type Register = Box<dyn FnOnce(&Jobs, WeakContext) -> Result<()> + Send>;
/// Builds a declared schedule for its module's producer.
type BuildSchedule = Box<dyn FnOnce(&Producer) -> Result<Schedule> + Send>;

struct TypeDeclaration {
    job_type: &'static str,
    grant: fn(Grants) -> Grants,
    register: Register,
}

struct ScheduleDeclaration {
    name: String,
    job_type: &'static str,
    build: BuildSchedule,
}

impl std::fmt::Debug for JobDeclarations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobDeclarations")
            .field(
                "types",
                &self.types.iter().map(|t| t.job_type).collect::<Vec<_>>(),
            )
            .field(
                "schedules",
                &self.schedules.iter().map(|s| &s.name).collect::<Vec<_>>(),
            )
            .finish()
    }
}

fn grant<J: Job>(grants: Grants) -> Grants {
    grants.job::<J>()
}

impl JobDeclarations {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.schedules.is_empty()
    }

    /// Declare job type `J` with its handler.
    pub fn job<J, H, Fut>(&mut self, handler: H)
    where
        J: Job,
        H: Fn(J, JobContext, AppContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), JobError>> + Send + 'static,
    {
        let register = move |jobs: &Jobs, weak: WeakContext| {
            let handler = Arc::new(handler);
            jobs.register::<J, _>(move |job: J, context: JobContext| {
                let handler = Arc::clone(&handler);
                let weak = weak.clone();
                async move {
                    let Some(app) = weak.upgrade() else {
                        // The application is gone (shutting down): another instance, or
                        // this one after a restart, runs it.
                        return Err(JobError::retry("the application is shutting down"));
                    };
                    handler(job, context, app).await
                }
            })
        };
        self.types.push(TypeDeclaration {
            job_type: J::TYPE,
            grant: grant::<J>,
            register: Box::new(register),
        });
    }

    /// Declare job type `J`, which sandboxed packages may enqueue too (through a producer of
    /// their own: [`JobSystem::package_producer`]), with its handler.
    pub(crate) fn package_job<J, H, Fut>(&mut self, handler: H)
    where
        J: Job,
        H: Fn(J, JobContext, AppContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), JobError>> + Send + 'static,
    {
        let register = move |jobs: &Jobs, weak: WeakContext| {
            let handler = Arc::new(handler);
            jobs.register_package_type::<J, _>(move |job: J, context: JobContext| {
                let handler = Arc::clone(&handler);
                let weak = weak.clone();
                async move {
                    let Some(app) = weak.upgrade() else {
                        return Err(JobError::retry("the application is shutting down"));
                    };
                    handler(job, context, app).await
                }
            })
        };
        self.types.push(TypeDeclaration {
            job_type: J::TYPE,
            grant: grant::<J>,
            register: Box::new(register),
        });
    }

    /// Declare a schedule firing `job` (of a type this module declared) on `every`. `name`
    /// is dot-separated lower-case `snake_case`, unique within the module.
    pub fn schedule<J: Job + 'static>(&mut self, name: &str, every: Every, job: J) {
        self.schedule_as(name, every, job, |job| job);
    }

    /// [`schedule`](Self::schedule), each job with at most `attempts` attempts of at most
    /// `timeout` instead of the configured ones.
    pub fn long_schedule<J: Job + 'static>(
        &mut self,
        name: &str,
        every: Every,
        job: J,
        (attempts, timeout): (u32, Duration),
    ) {
        self.schedule_as(name, every, job, move |job| {
            job.max_attempts(attempts).timeout(timeout)
        });
    }

    fn schedule_as<J: Job + 'static>(
        &mut self,
        name: &str,
        every: Every,
        job: J,
        with: impl FnOnce(NewJob) -> NewJob + Send + 'static,
    ) {
        let name = name.to_owned();
        let schedule_name = name.clone();
        self.schedules.push(ScheduleDeclaration {
            name,
            job_type: J::TYPE,
            build: Box::new(move |producer| {
                Schedule::with_job(schedule_name, every, with(NewJob::new(producer, &job)?))
            }),
        });
    }

    fn grants(&self) -> Grants {
        self.types
            .iter()
            .fold(Grants::new(), |grants, declared| (declared.grant)(grants))
    }
}

/// A registered schedule with what the scheduler last recorded of it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScheduleStatus {
    /// `<producer key>/<name>`.
    pub name: String,
    /// The timing as stored (`every:3600000000us`, `cron:0 3 * * *@UTC`).
    pub spec: String,
    /// `None` until a scheduler has seen the schedule.
    pub next_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_fired_at: Option<chrono::DateTime<chrono::Utc>>,
    /// This process has it registered (a stored schedule nobody registers any more is
    /// not).
    pub registered: bool,
}

/// The jobs system of an application.
#[derive(Debug, Clone)]
pub struct JobSystem {
    jobs: Jobs,
    producers: Arc<BTreeMap<String, Producer>>,
    /// Kept for the producers of plugins, which come and go while the site runs
    /// ([`package_producer`](Self::package_producer)); nothing hands it out.
    mint: Arc<ProducerMint>,
    refusals: Arc<crate::plugin_kept::Refusals>,
    settings: JobsSettings,
}

/// What follows a plugin's id in the producer of the notifications kept for it.
pub(crate) const KEPT: &str = ".kept";

impl JobSystem {
    /// The system on `db`, with a producer minted for each of `declared` (granted exactly
    /// what that module declared) and for the kernel.
    pub(crate) fn build(
        settings: &JobsSettings,
        db: Db,
        hooks: Arc<corlith_core::HookBus>,
        declared: &[(&'static str, &JobDeclarations)],
        granted: Vec<(&'static str, Grants)>,
    ) -> Result<Self> {
        let (jobs, mint) = Jobs::builder(db)
            .config(config_from(settings))
            .hooks(hooks)
            .build();
        let mut producers = mint_producers(&mint, declared)?;
        // Producers of the kernel's own modules, granted what the module crate says it needs
        // (the mail module registers its handlers itself).
        for (module, grants) in granted {
            let producer = mint
                .module(module, grants)
                .map_err(|error| Error::config(format!("job producer of `{module}`: {error}")))?;
            if producers.insert(module.to_owned(), producer).is_some() {
                return Err(Error::config(format!(
                    "job producer of `{module}` was declared twice"
                )));
            }
        }
        Ok(Self {
            jobs,
            producers: Arc::new(producers),
            mint: Arc::new(mint),
            settings: settings.clone(),
            refusals: Arc::default(),
        })
    }

    /// The plugins that had no place for what is kept for them.
    pub(crate) fn refusals(&self) -> &crate::plugin_kept::Refusals {
        &self.refusals
    }

    /// The queue and its operations (counts, list, retry, cancel, purge, prune, metrics).
    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// The producer minted for `module`, which may enqueue exactly the job types (and queues)
    /// the module declared. Errors for a module that declared none. Not reachable from the shared
    /// context: the kernel hands each module its own while the application is assembled
    /// ([`Module::job_producer`](crate::Module::job_producer)); the kernel keeps the rest
    /// (fifth review V11).
    fn minted(&self, module: &str) -> Result<Producer> {
        self.producers.get(module).cloned().ok_or_else(|| {
            Error::not_found(format!(
                "a job producer for module `{module}` (it declared no job types)"
            ))
        })
    }

    /// Queue the schedule's backup job for now, as the module that runs it: at most one asked
    /// for waits or is at work at a time.
    pub(crate) async fn ask_for_backup_in(&self, tx: &mut Tx) -> Result<Enqueued> {
        use crate::backup::schedule::{LIMITS, MODULE, MakeBackup};
        let (attempts, timeout) = LIMITS;
        let job = NewJob::new(&self.minted(MODULE)?, &MakeBackup { asked: true })?
            .max_attempts(attempts)
            .timeout(timeout)
            .unique_key("asked");
        self.jobs.enqueue_in(tx, job).await
    }

    /// Enqueue one of the kernel's own jobs as the kernel (tests of those jobs): compiled only
    /// with the `testing` feature, which no production build enables, so the kernel's producer
    /// is unreachable from running applications.
    #[cfg(feature = "testing")]
    pub async fn enqueue_kernel_job<J: Job>(&self, job: &J) -> Result<Enqueued> {
        let producer = self.minted(KERNEL_PRODUCER)?;
        self.jobs.enqueue(NewJob::new(&producer, job)?).await
    }

    /// The mail module's producer (kernel-internal: the mailer is built from it, once).
    pub(crate) fn mail_producer(&self) -> Result<Producer> {
        self.minted(crate::mail::MAIL_MODULE)
    }

    /// The producer of plugin `id`: granted the one job type of plugins, on the packages' queue,
    /// and held to `[jobs.quotas]`. Kernel-internal: `id` is always the host's.
    pub(crate) fn package_producer(&self, id: &corlith_core::Identifier) -> Result<Producer> {
        let grants = Grants::new().job::<crate::plugin_mail_jobs::PluginJob>();
        let producer = self.mint.package(id.as_str(), grants)?;
        let quotas = &self.settings.quotas;
        self.jobs.set_quota(
            &producer,
            Quota {
                max_pending: quotas.package_max_pending,
                // The limit is the plugin's payload's; the job adds whose it is and its name.
                max_payload_bytes: quotas.package_max_payload_bytes.saturating_add(1024),
                max_pending_bytes: u64::MAX,
                queue: None,
                min_schedule_interval: Duration::from_secs(60),
                max_schedules: usize::MAX,
                max_priority: 0,
                max_delay: Duration::from_secs(
                    corlith_plugin::services::MAX_JOB_DELAY_SECS.saturating_add(60),
                ),
            },
        );
        Ok(producer)
    }

    /// The producer of the notifications kept for plugin `id` ([`crate::plugin_kept`]), with a
    /// quota and a queue apart from those of its own jobs. No plugin id has a dot, so it is nobody else's.
    pub(crate) fn kept_producer(&self, id: &corlith_core::Identifier) -> Result<Producer> {
        let grants = Grants::new().job::<crate::plugin_kept::KeptNotification>();
        let producer = self.mint.package(&format!("{id}{KEPT}"), grants)?;
        self.jobs.set_quota(
            &producer,
            Quota {
                max_pending: crate::plugin_kept::MOST_KEPT,
                max_pending_bytes: crate::plugin_kept::MOST_KEPT_BYTES,
                queue: Some(crate::plugin_kept::QUEUE),
                max_priority: 0,
                max_schedules: 0,
                ..Quota::MODULE
            },
        );
        Ok(producer)
    }

    /// The producer of `module`, if it has one: for the kernel to hand to that module only.
    pub(crate) fn hand_out(&self, module: &str) -> Option<Producer> {
        // The kernel's own producer is never handed to a module (reserved names cannot be a
        // module's, sixth review W8; this is the second lock).
        if module == KERNEL_PRODUCER {
            return None;
        }
        self.producers.get(module).cloned()
    }

    /// The queues of this site, by name: those its workers serve and those that hold jobs.
    pub async fn queue_names(&self) -> Result<Vec<String>> {
        let mut names: std::collections::BTreeSet<String> =
            self.settings.queues.keys().cloned().collect();
        names.extend(
            self.jobs
                .counts()
                .await?
                .into_iter()
                .map(|count| count.queue),
        );
        Ok(names.into_iter().collect())
    }

    /// How many jobs match `filter` (its paging is ignored).
    pub async fn matching(&self, filter: &JobFilter) -> Result<u64> {
        let mut select = Query::select();
        select
            .expr(corlith_db::sea_query::Func::count(
                corlith_db::sea_query::Expr::col(corlith_db::sea_query::Asterisk),
            ))
            .from("jobs");
        let mut narrow = |column: &str, value: Option<&str>| {
            if let Some(value) = value {
                select.and_where(corlith_db::sea_query::ExprTrait::eq(
                    corlith_db::sea_query::Expr::col(column.to_owned()),
                    value,
                ));
            }
        };
        narrow("state", filter.state.map(JobState::as_str));
        narrow("queue", filter.queue.as_deref());
        narrow("job_type", filter.job_type.as_deref());
        narrow("producer", filter.producer.as_deref());
        let (count,): (i64,) = self.jobs.db().fetch_one(&select).await?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// The `[jobs]` settings this system was built from.
    pub fn settings(&self) -> &JobsSettings {
        &self.settings
    }

    /// Start workers for the configured queues, and the scheduler and lease recovery.
    /// Stop them with [`Worker::shutdown`].
    pub fn start_worker(&self) -> Result<Worker> {
        self.start_worker_with(|_| {})
    }

    /// [`start_worker`](Self::start_worker) with the configuration adjusted (intervals,
    /// grace period).
    pub fn start_worker_with(&self, adjust: impl FnOnce(&mut WorkerConfig)) -> Result<Worker> {
        let mut config = worker_config_from(&self.settings);
        adjust(&mut config);
        Worker::start(self.jobs.clone(), config)
    }

    /// Register the declared handlers and schedules (the application exists now, so
    /// handlers can reach it).
    pub(crate) fn register(
        &self,
        weak: &WeakContext,
        declared: Vec<(&'static str, JobDeclarations)>,
        preview: &corlith_core::settings::PreviewSettings,
    ) -> Result<()> {
        for (module, declarations) in declared {
            let producer = self.minted(module)?;
            let context = |error: Error| {
                Error::config(format!("module `{module}` failed to declare jobs: {error}"))
            };
            let mut schedules = declarations.schedules;
            for declared in declarations.types {
                (declared.register)(&self.jobs, weak.clone()).map_err(context)?;
            }
            for declared in schedules.drain(..) {
                if !self.jobs.is_registered(declared.job_type) {
                    return Err(context(Error::invalid(
                        "schedule",
                        format!(
                            "`{}` fires `{}`, which has no handler",
                            declared.name, declared.job_type
                        ),
                    )));
                }
                if !crate::preview::fires(preview, declared.job_type) {
                    continue;
                }
                let schedule = (declared.build)(&producer).map_err(context)?;
                self.jobs.add_schedule(schedule).map_err(context)?;
            }
        }
        Ok(())
    }

    /// The registered schedules with what the scheduler stored of them (`next_at`,
    /// `last_fired_at`); stored rows nobody registers any more are listed as such.
    pub async fn schedules(&self) -> Result<Vec<ScheduleStatus>> {
        let registered = self.jobs.schedule_names();
        let rows: Vec<(String, String, Timestamp, Option<Timestamp>)> = self
            .jobs
            .db()
            .fetch_all(
                &Query::select()
                    .columns(["name", "spec", "next_at", "last_fired_at"])
                    .from("job_schedules")
                    .order_by("name", Order::Asc)
                    .to_owned(),
            )
            .await?;
        let mut statuses: Vec<ScheduleStatus> = rows
            .into_iter()
            .map(|(name, spec, next_at, last_fired_at)| ScheduleStatus {
                registered: registered.contains(&name),
                name,
                spec,
                next_at: Some(next_at.as_datetime()),
                last_fired_at: last_fired_at.map(|at| at.as_datetime()),
            })
            .collect();
        // Registered but not yet seen by a scheduler: no stored row yet.
        for name in registered {
            if !statuses.iter().any(|status| status.name == name) {
                statuses.push(ScheduleStatus {
                    name,
                    spec: String::new(),
                    next_at: None,
                    last_fired_at: None,
                    registered: true,
                });
            }
        }
        statuses.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(statuses)
    }
}

fn mint_producers(
    mint: &ProducerMint,
    declared: &[(&'static str, &JobDeclarations)],
) -> Result<BTreeMap<String, Producer>> {
    let mut producers = BTreeMap::new();
    for (module, declarations) in declared {
        if declarations.types.is_empty() && declarations.schedules.is_empty() {
            continue;
        }
        let producer = mint
            .module(module, declarations.grants())
            .map_err(|error| Error::config(format!("job producer of `{module}`: {error}")))?;
        producers.insert((*module).to_owned(), producer);
    }
    Ok(producers)
}

// ---------------------------------------------------------------------------------------
// The kernel's own jobs.

macro_rules! unit_job {
    ($name:ident, $type:literal, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Default, Serialize, Deserialize)]
        pub struct $name {}

        impl Job for $name {
            const TYPE: &'static str = $type;
            fn summary(&self) -> serde_json::Value {
                serde_json::json!({ "job": $type })
            }
        }
    };
}

unit_job!(
    SessionCleanup,
    "kernel.sessions_cleanup",
    "Delete expired sessions from the database."
);
unit_job!(
    PluginMaintenance,
    "kernel.plugins_maintain",
    "Activate staged releases that finished their soak period and record failed probations."
);
unit_job!(
    CachePrune,
    "kernel.cache_prune",
    "Delete expired cache entries and compact old invalidations."
);
unit_job!(
    JobsPrune,
    "kernel.jobs_prune",
    "Delete finished jobs past their retention."
);
unit_job!(
    MailPrune,
    "kernel.mail_prune",
    "Delete stale mail rate counters and delivery records, and unconfirmed sign-ups that are over (whether or not sign-up is open)."
);

/// What the kernel's jobs need that is not in the application context: the unguarded
/// database (for the session store), and the settings.
pub(crate) struct KernelJobWiring {
    /// `Some` when sessions are kept in the database.
    pub sessions: Option<(Db, Option<Db>)>,
    pub cache_database: Option<Db>,
    pub settings: corlith_core::Settings,
}

/// The kernel's declarations: its schedules and their handlers.
pub(crate) fn kernel_declarations(wiring: KernelJobWiring) -> Result<JobDeclarations> {
    let mut declarations = JobDeclarations::default();
    let every = |period: Duration| Every::interval(period);

    if let Some((db, owner)) = wiring.sessions {
        let store: Arc<tokio::sync::OnceCell<corlith_http::session::DbSessionStore>> =
            Arc::default();
        declarations.job::<SessionCleanup, _, _>(move |_, _, _| {
            let (store, db, owner) = (Arc::clone(&store), db.clone(), owner.clone());
            async move {
                use tower_sessions::session_store::ExpiredDeletion;
                let store = store
                    .get_or_try_init(|| async {
                        corlith_http::session::store_for_role(&db, owner.as_ref()).await
                    })
                    .await?;
                store
                    .delete_expired()
                    .await
                    .map_err(|error| JobError::retry(format!("deleting sessions: {error}")))
            }
        });
        declarations.schedule(SessionCleanup::TYPE, every(HOURLY)?, SessionCleanup {});
    }

    declarations.job::<PluginMaintenance, _, _>(|_, mut job: JobContext, ctx: AppContext| async move {
        if job.is_cancelled() {
            return Ok(());
        }
        let work = async {
            let now = unix_now();
            if ctx.plugins.maintenance_due(now).await? {
                let done = crate::governance::plugins::maintain(&ctx, None).await?;
                for event in &done.probation {
                    tracing::error!(plugin = %event.id, version = %event.version, detail = %event.detail, "plugin version failed its probation");
                }
                for (id, version) in &done.promoted {
                    tracing::info!(plugin = %id, %version, "release soaked; activated");
                }
            }
            Ok::<_, Error>(())
        };
        tokio::select! {
            result = work => result.map_err(JobError::from),
            () = job.cancelled() => Ok(()),
        }
    });
    declarations.schedule(
        PluginMaintenance::TYPE,
        every(Duration::from_secs(
            wiring.settings.jobs.maintenance_interval_secs,
        ))?,
        PluginMaintenance {},
    );

    if let Some(db) = wiring.cache_database {
        let retention = Duration::from_secs(wiring.settings.cache.tag_retention_secs);
        declarations.job::<CachePrune, _, _>(move |_, _, ctx: AppContext| {
            let db = db.clone();
            async move {
                let backend = corlith_cache::DatabaseBackend::new(db, Arc::clone(&ctx.clock));
                let report = backend.prune(retention).await?;
                tracing::debug!(?report, "pruned the cache");
                Ok(())
            }
        });
        declarations.schedule(CachePrune::TYPE, every(HOURLY)?, CachePrune {});
    }

    let retention = retention_from(&wiring.settings.jobs);
    declarations.job::<JobsPrune, _, _>(move |_, _, ctx: AppContext| async move {
        let pruned = ctx.jobs.jobs().prune(&retention).await?;
        if pruned > 0 {
            tracing::info!(pruned, "pruned finished jobs");
        }
        Ok(())
    });
    declarations.schedule(JobsPrune::TYPE, every(HOURLY)?, JobsPrune {});

    // Seventh review X10: the mail module's tables and pending sign-ups (through the gate:
    // they are accounts) are pruned on a schedule, not only when someone signs up.
    declarations.job::<MailPrune, _, _>(move |_, _, ctx: AppContext| async move {
        let mail = ctx
            .mail
            .mailer()
            .prune(MAIL_COUNTER_RETENTION, MAIL_DELIVERY_RETENTION)
            .await?;
        let sign_ups = crate::governance::prune_sign_ups(&ctx).await?;
        if mail + sign_ups > 0 {
            tracing::info!(mail, sign_ups, "pruned mail records and sign-ups");
        }
        Ok(())
    });
    declarations.schedule(MailPrune::TYPE, every(HOURLY)?, MailPrune {});
    Ok(declarations)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_map_onto_the_crates_configuration() {
        let mut settings = JobsSettings::default();
        settings.quotas.module_max_pending = 7;
        settings.max_attempts = 3;
        settings.queues.insert("slow".to_owned(), 1);
        let config = config_from(&settings);
        assert_eq!(config.module_quota.max_pending, 7);
        assert_eq!(config.max_attempts, 3);
        let worker = worker_config_from(&settings);
        assert!(
            worker
                .queues
                .iter()
                .any(|q| q.name == "slow" && q.concurrency == 1)
        );
        assert!(worker.prune_interval.is_none(), "pruning is a schedule");
        for queue in ["mail", "mail_resets", "notifications"] {
            assert!(config.never_paused.iter().any(|never| never == queue));
        }
        assert_eq!(config.shared_queues, ["notifications"]);
        assert_eq!(worker.schedule_interval, Some(Duration::from_secs(5)));
        let retention = retention_from(&settings);
        assert_eq!(retention.dead, Duration::from_secs(30 * 24 * 3600));
    }
}
