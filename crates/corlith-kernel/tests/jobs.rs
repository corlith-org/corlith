//! Background jobs in the running application: modules declare job types and schedules, the
//! kernel mints each module's producer with exactly what it declared, workers and the
//! scheduler start with the application and stop gracefully, several instances on one
//! database fire a scheduled job once, and the kernel's own periodic work is registered as
//! schedules.

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use corlith_core::Error;
use corlith_db::Db;
use corlith_kernel::jobs::Producer;
use corlith_kernel::jobs::{
    CachePrune, Enqueued, Every, Job, JobContext, JobError, JobState, JobsPrune, NewJob,
    PluginMaintenance, SessionCleanup,
};
use corlith_kernel::{App, AppBuilder, Module, Registrar};
use corlith_plugin::hook_policy::Classification;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize)]
struct Work {
    label: String,
}

impl Job for Work {
    const TYPE: &'static str = "probe.work";
    fn summary(&self) -> serde_json::Value {
        serde_json::json!({ "label": self.label })
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Tick {}

impl Job for Tick {
    const TYPE: &'static str = "probe.tick";
}

/// Runs until it is cancelled or the application stops; records that it started and why it
/// ended.
#[derive(Debug, Serialize, Deserialize)]
struct Wait {}

impl Job for Wait {
    const TYPE: &'static str = "probe.wait";
}

/// Takes `ms` milliseconds, then succeeds.
#[derive(Debug, Serialize, Deserialize)]
struct Slow {
    ms: u64,
}

impl Job for Slow {
    const TYPE: &'static str = "probe.slow";
}

#[derive(Debug, Default)]
struct Seen {
    app_name: Mutex<Option<String>>,
    ran: AtomicU64,
    ticks: Mutex<Vec<Uuid>>,
    /// The `probe.tick` ticks this instance's scheduler fired (`schedule.fired`), recorded from
    /// before the scheduler starts.
    fired: Mutex<Vec<String>>,
    wait_started: AtomicBool,
    wait_cancelled: AtomicBool,
    slow_started: AtomicBool,
    slow_finished: AtomicBool,
}

#[derive(Debug, Clone, Default)]
struct Probe {
    seen: Arc<Seen>,
    /// Handed to the module while the application is assembled (the only way to get one).
    producer: Arc<std::sync::OnceLock<Producer>>,
}

impl Module for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn job_producer(&self, producer: Producer) {
        self.producer.set(producer).expect("handed over once");
    }

    fn register(&self, registrar: &mut Registrar) {
        let seen = Arc::clone(&self.seen);
        registrar.job::<Work, _, _>(move |_job, _context, app| {
            let seen = Arc::clone(&seen);
            async move {
                *seen.app_name.lock().expect("lock") = Some(app.settings.app.name.clone());
                seen.ran.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        });
        let seen = Arc::clone(&self.seen);
        registrar.job::<Tick, _, _>(move |_job, context, _app| {
            let seen = Arc::clone(&seen);
            async move {
                seen.ticks.lock().expect("lock").push(context.id());
                Ok(())
            }
        });
        let seen = Arc::clone(&self.seen);
        registrar.job::<Wait, _, _>(move |_job, mut context: JobContext, _app| {
            let seen = Arc::clone(&seen);
            async move {
                seen.wait_started.store(true, Ordering::SeqCst);
                context.cancelled().await;
                seen.wait_cancelled.store(true, Ordering::SeqCst);
                Ok(())
            }
        });
        let seen = Arc::clone(&self.seen);
        registrar.job::<Slow, _, _>(move |job, _context, _app| {
            let seen = Arc::clone(&seen);
            async move {
                seen.slow_started.store(true, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(job.ms)).await;
                seen.slow_finished.store(true, Ordering::SeqCst);
                Ok(())
            }
        });
        let seen = Arc::clone(&self.seen);
        registrar.hook(
            "schedule.fired",
            0,
            corlith_core::handler_fn(move |payload: serde_json::Value| {
                let seen = Arc::clone(&seen);
                async move {
                    if payload["schedule"] == serde_json::json!("probe.tick") {
                        seen.fired
                            .lock()
                            .expect("lock")
                            .push(payload["tick"].to_string());
                    }
                    Ok(payload)
                }
            }),
        );
        registrar.schedule(
            "probe.tick",
            Every::interval(Duration::from_secs(1)).expect("an interval"),
            Tick {},
        );
    }
}

/// A module that declares nothing (and so is handed no producer).
#[derive(Default)]
struct Quiet {
    handed: Arc<AtomicBool>,
}

impl Module for Quiet {
    fn name(&self) -> &'static str {
        "quiet"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn job_producer(&self, _producer: Producer) {
        self.handed.store(true, Ordering::SeqCst);
    }
}

fn fast_worker(builder: AppBuilder) -> AppBuilder {
    builder.jobs_workers(true).worker_config(|config| {
        config.poll_interval = Duration::from_millis(50);
        config.schedule_interval = Some(Duration::from_millis(200));
        config.lease = Duration::from_secs(2);
        config.heartbeat = Duration::from_millis(200);
    })
}

async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..300 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn state_of(app: &App, id: Uuid) -> JobState {
    app.context()
        .jobs
        .jobs()
        .get(id)
        .await
        .expect("reads")
        .expect("exists")
        .state
}

async fn enqueue<J: Job>(app: &App, module: &Probe, job: &J) -> Enqueued {
    let ctx = app.context();
    let producer = module
        .producer
        .get()
        .expect("the module was handed a producer");
    ctx.jobs
        .jobs()
        .enqueue(NewJob::new(producer, job).expect("a job"))
        .await
        .expect("enqueued")
}

#[corlith_db::test]
async fn a_declared_job_runs_with_the_application_context(db: Db) {
    let probe = Probe::default();
    let app = fast_worker(AppBuilder::testing(db).module(probe.clone()))
        .build()
        .await
        .expect("builds");
    let job = enqueue(
        &app,
        &probe,
        &Work {
            label: "first".into(),
        },
    )
    .await;
    eventually("the job to succeed", || async {
        state_of(&app, job.id).await == JobState::Succeeded
    })
    .await;
    assert_eq!(
        probe.seen.app_name.lock().expect("lock").as_deref(),
        Some(app.context().settings.app.name.as_str()),
        "the handler got the application"
    );
    // The administrator sees the job's own summary, never its payload.
    let info = app
        .context()
        .jobs
        .jobs()
        .get(job.id)
        .await
        .expect("reads")
        .expect("exists");
    assert_eq!(info.summary, serde_json::json!({ "label": "first" }));
    assert_eq!(info.producer, "module:probe");
}

#[corlith_db::test]
async fn a_module_is_handed_a_producer_for_what_it_declared_and_nothing_else(db: Db) {
    let probe = Probe::default();
    let quiet = Quiet::default();
    let handed = Arc::clone(&quiet.handed);
    let app = AppBuilder::testing(db)
        .module(probe.clone())
        .module(quiet)
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let producer = probe.producer.get().expect("declared, so handed over");
    assert_eq!(producer.key(), "module:probe");
    let types: Vec<&str> = producer.grants().types().collect();
    assert_eq!(
        types,
        ["probe.slow", "probe.tick", "probe.wait", "probe.work"]
    );
    // Another module's (the kernel's) job types are not its to enqueue.
    let refused = ctx
        .jobs
        .jobs()
        .enqueue(NewJob::new(producer, &JobsPrune {}).expect("a job"))
        .await
        .expect_err("not granted");
    assert!(matches!(refused, Error::AccessDenied(_)), "{refused}");
    // And a module that declared nothing is handed none.
    assert!(
        !handed.load(Ordering::SeqCst),
        "a module that declared nothing was handed a producer"
    );
}

/// The mint is the host's capability: no module, plugin, admin page or command can reach it.
/// It is used in exactly one place of the kernel and named nowhere else in the workspace's
/// application code.
#[test]
fn the_producer_mint_is_named_only_where_the_kernel_mints() {
    let crates = std::fs::canonicalize(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .expect("the crates directory");
    let mut offenders = Vec::new();
    for krate in [
        "corlith-kernel",
        "corlith-admin",
        "corlith-cli",
        "corlith-plugin",
        "corlith-http",
        "corlith-entity",
        "corlith-auth",
        "corlith-ai",
        "corlith-media",
    ] {
        scan(&crates.join(krate).join("src"), &mut offenders);
    }
    assert_eq!(offenders, ["corlith-kernel/src/jobs.rs"], "{offenders:?}");

    fn scan(dir: &std::path::Path, offenders: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                scan(&path, offenders);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("source");
                let code: String = text
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join("\n");
                if code.contains("ProducerMint") {
                    let name = path.to_string_lossy().replace('\\', "/");
                    let at = name.rfind("/corlith-").expect("a crate path");
                    offenders.push(name[at + 1..].to_owned());
                }
            }
        }
    }
}

#[corlith_db::test]
async fn a_running_handler_is_told_to_stop_when_its_job_is_cancelled(db: Db) {
    let probe = Probe::default();
    let app = fast_worker(AppBuilder::testing(db).module(probe.clone()))
        .build()
        .await
        .expect("builds");
    let job = enqueue(&app, &probe, &Wait {}).await;
    eventually("the handler to start", || async {
        probe.seen.wait_started.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(state_of(&app, job.id).await, JobState::Running);
    let outcome = app
        .context()
        .jobs
        .jobs()
        .cancel(job.id)
        .await
        .expect("cancels");
    assert_eq!(outcome, corlith_kernel::jobs::CancelOutcome::Requested);
    eventually("the handler to see the cancellation", || async {
        probe.seen.wait_cancelled.load(Ordering::SeqCst)
    })
    .await;
    eventually("the job to end", || async {
        state_of(&app, job.id).await.is_final()
    })
    .await;
}

#[corlith_db::test]
async fn the_kernels_periodic_work_is_registered_as_named_schedules(db: Db) {
    let raw = db.clone();
    let app = AppBuilder::testing(db)
        .module(Probe::default())
        .build()
        .await
        .expect("builds");
    let names = app.context().jobs.jobs().schedule_names();
    for expected in [
        "module:kernel/kernel.plugins_maintain",
        "module:kernel/kernel.cache_prune",
        "module:kernel/kernel.jobs_prune",
        "module:probe/probe.tick",
    ] {
        assert!(names.iter().any(|name| name == expected), "{names:?}");
    }
    // Tests keep sessions in memory: there is nothing to clean up.
    assert!(
        !names.iter().any(|name| name.contains("sessions_cleanup")),
        "{names:?}"
    );
    // The documented list names what is registered.
    for (name, _, _) in corlith_kernel::jobs::SCHEDULES {
        if name != SessionCleanup::TYPE {
            assert!(
                names.iter().any(|known| known.ends_with(name)),
                "{name} in {names:?}"
            );
        }
    }
    let with_sessions = AppBuilder::testing(raw)
        .database_sessions()
        .build()
        .await
        .expect("builds with sessions in the database");
    assert!(
        with_sessions
            .context()
            .jobs
            .jobs()
            .schedule_names()
            .iter()
            .any(|name| name == "module:kernel/kernel.sessions_cleanup")
    );
}

/// Where the session store keeps its sessions: its own schema on Postgres.
fn sessions_table(backend: corlith_db::Backend) -> corlith_db::sea_query::TableRef {
    use corlith_db::sea_query::Alias;
    match backend {
        corlith_db::Backend::Postgres => {
            (Alias::new("tower_sessions"), Alias::new("session")).into()
        }
        _ => Alias::new(corlith_http::session::SESSION_TABLE).into(),
    }
}

#[corlith_db::test]
async fn the_kernels_own_jobs_run(db: Db) {
    let raw = db.clone();
    let app = fast_worker(AppBuilder::testing(db).database_sessions())
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    // An expired session and a live one, written the way the session store does.
    let store = corlith_http::session::store_for(&raw)
        .await
        .expect("the store");
    for days in [-1_i64, 1] {
        use tower_sessions::SessionStore;
        let mut record = tower_sessions::session::Record {
            id: tower_sessions::session::Id::default(),
            data: Default::default(),
            expiry_date: tower_sessions::cookie::time::OffsetDateTime::now_utc()
                + tower_sessions::cookie::time::Duration::days(days),
        };
        store.create(&mut record).await.expect("saved");
    }
    let count = || async {
        let (count,): (i64,) = ctx
            .db
            .fetch_one(
                &corlith_db::sea_query::Query::select()
                    .expr(corlith_db::sea_query::Func::count(
                        corlith_db::sea_query::Expr::col(corlith_db::sea_query::Asterisk),
                    ))
                    .from(sessions_table(ctx.db.backend()))
                    .to_owned(),
            )
            .await
            .expect("counts");
        count
    };
    assert_eq!(count().await, 2);
    let mut ids = Vec::new();
    ids.push(
        app.context()
            .jobs
            .enqueue_kernel_job(&SessionCleanup {})
            .await
            .expect("enqueued")
            .id,
    );
    ids.push(
        app.context()
            .jobs
            .enqueue_kernel_job(&PluginMaintenance {})
            .await
            .expect("enqueued")
            .id,
    );
    ids.push(
        app.context()
            .jobs
            .enqueue_kernel_job(&CachePrune {})
            .await
            .expect("enqueued")
            .id,
    );
    ids.push(
        app.context()
            .jobs
            .enqueue_kernel_job(&JobsPrune {})
            .await
            .expect("enqueued")
            .id,
    );
    for id in ids {
        eventually("a kernel job to succeed", || async {
            state_of(&app, id).await == JobState::Succeeded
        })
        .await;
    }
    assert_eq!(count().await, 1, "only the expired session was deleted");
}

/// Two applications on one database run every schedule's scheduler, and exactly one of them
/// fires each tick: no tick fires twice (the ticks the two instances report firing are
/// distinct — each instance's probe is registered through its module, before its scheduler
/// starts, so a tick fired while the second instance is still being built is seen too), no
/// job runs twice, and the count fits the whole seconds between the first instance's start and
/// the end (twenty-third review P11).
#[corlith_db::test]
async fn two_instances_fire_a_scheduled_job_once(db: Db) {
    let (first, second) = (Probe::default(), Probe::default());
    let dir = tempfile::tempdir().expect("dir");
    let build = |probe: Probe| {
        let (db, dir) = (db.clone(), dir.path().to_owned());
        async move {
            fast_worker(AppBuilder::testing(db).plugins_dir(dir).module(probe))
                .build()
                .await
                .expect("builds")
        }
    };
    let started = std::time::Instant::now();
    let one = build(first.clone()).await;
    let two = build(second.clone()).await;
    // Ticks fall on whole seconds; let several pass.
    tokio::time::sleep(Duration::from_millis(4_200)).await;
    // Runs before jobs: a job can only have run if it was there to be listed.
    let ran: Vec<Uuid> = first
        .seen
        .ticks
        .lock()
        .expect("lock")
        .iter()
        .chain(second.seen.ticks.lock().expect("lock").iter())
        .copied()
        .collect();
    let rows = one
        .context()
        .jobs
        .jobs()
        .list(&corlith_kernel::jobs::JobFilter {
            job_type: Some("probe.tick".into()),
            limit: 100,
            ..Default::default()
        })
        .await
        .expect("lists");
    let ticks: Vec<String> = first
        .seen
        .fired
        .lock()
        .expect("lock")
        .iter()
        .chain(second.seen.fired.lock().expect("lock").iter())
        .cloned()
        .collect();
    // Whole-second ticks that may fall between the first start and now, at most.
    let window = started.elapsed().as_secs() + 1;
    let distinct_ticks: std::collections::BTreeSet<_> = ticks.iter().collect();
    assert_eq!(
        distinct_ticks.len(),
        ticks.len(),
        "a tick fired twice: {ticks:?}"
    );
    assert!(ticks.len() >= 3, "it fired: {ticks:?}");
    assert!(
        ticks.len() as u64 <= window,
        "fired once per tick, not per instance: {} in {window} seconds",
        ticks.len()
    );
    let distinct: std::collections::BTreeSet<_> = ran.iter().collect();
    assert_eq!(distinct.len(), ran.len(), "no job ran twice");
    assert!(
        ran.len() <= rows.len() && rows.len() as u64 <= window,
        "{} runs, {} jobs in {window} seconds",
        ran.len(),
        rows.len()
    );
    drop((one, two));
}

#[corlith_db::test]
async fn shutdown_lets_a_running_job_finish_within_the_grace_period(db: Db) {
    let probe = Probe::default();
    let mut app = fast_worker(AppBuilder::testing(db).module(probe.clone()))
        .build()
        .await
        .expect("builds");
    let job = enqueue(&app, &probe, &Slow { ms: 600 }).await;
    eventually("the job to start", || async {
        probe.seen.slow_started.load(Ordering::SeqCst)
    })
    .await;
    assert!(!probe.seen.slow_finished.load(Ordering::SeqCst));
    let report = app.shutdown_workers().await.expect("workers were running");
    assert_eq!((report.finished, report.released), (1, 0), "{report:?}");
    assert!(probe.seen.slow_finished.load(Ordering::SeqCst));
    assert_eq!(state_of(&app, job.id).await, JobState::Succeeded);
    assert!(!app.has_workers());
}

#[corlith_db::test]
async fn shutdown_hands_back_a_job_that_outlasts_the_grace_period(db: Db) {
    let probe = Probe::default();
    let mut app = AppBuilder::testing(db)
        .module(probe.clone())
        .jobs_workers(true)
        .worker_config(|config| {
            config.poll_interval = Duration::from_millis(50);
            config.shutdown_grace = Duration::from_millis(300);
            config.lease = Duration::from_secs(30);
            config.heartbeat = Duration::from_secs(5);
        })
        .build()
        .await
        .expect("builds");
    let job = enqueue(&app, &probe, &Wait {}).await;
    eventually("the job to start", || async {
        probe.seen.wait_started.load(Ordering::SeqCst)
    })
    .await;
    let report = app.shutdown_workers().await.expect("workers were running");
    assert_eq!((report.finished, report.released), (0, 1), "{report:?}");
    // Handed back: pending again, and the attempt does not count.
    let info = app
        .context()
        .jobs
        .jobs()
        .get(job.id)
        .await
        .expect("reads")
        .expect("exists");
    assert_eq!(info.state, JobState::Pending);
    assert_eq!(info.attempts, 0);
}

/// Forty-fourth review AK2 (exploit): an application dropped while a job ran — not shut down
/// first, as `serve` and `jobs work` do — left the handler running on with its hooks gone, where
/// an access question answered an ordinary "no" and a notification reached no one. Dropping the
/// application stops the running handler at once and hands its job back (pending, the attempt
/// not counted). The other direction (`shutdown_lets_a_running_job_finish_within_the_grace_period`): shut down
/// first, the handler finishes.
#[corlith_db::test]
async fn dropping_the_application_stops_its_running_handlers(db: Db) {
    let probe = Probe::default();
    let app = AppBuilder::testing(db.clone())
        .module(probe.clone())
        .jobs_workers(true)
        .worker_config(|config| {
            config.poll_interval = Duration::from_millis(50);
            config.lease = Duration::from_secs(30);
            config.heartbeat = Duration::from_secs(5);
        })
        .build()
        .await
        .expect("builds");
    let job = enqueue(&app, &probe, &Slow { ms: 1500 }).await;
    eventually("the job to start", || async {
        probe.seen.slow_started.load(Ordering::SeqCst)
    })
    .await;
    drop(app);
    let later = AppBuilder::testing(db).build().await.expect("builds");
    eventually("the job to be handed back", || async {
        state_of(&later, job.id).await == JobState::Pending
    })
    .await;
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(
        !probe.seen.slow_finished.load(Ordering::SeqCst),
        "the handler was stopped, not left to finish"
    );
    let info = later
        .context()
        .jobs
        .jobs()
        .get(job.id)
        .await
        .expect("reads")
        .expect("exists");
    assert_eq!((info.state, info.attempts), (JobState::Pending, 0));
}

/// `serve` stops the workers after the server has drained its requests.
#[corlith_db::test]
async fn serve_stops_the_workers_gracefully(db: Db) {
    let probe = Probe::default();
    let app = fast_worker(AppBuilder::testing(db.clone()).module(probe.clone()))
        .build()
        .await
        .expect("builds");
    let job = enqueue(&app, &probe, &Slow { ms: 500 }).await;
    eventually("the job to start", || async {
        probe.seen.slow_started.load(Ordering::SeqCst)
    })
    .await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("binds");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let ctx = app.context().clone();
    let server = tokio::spawn(app.serve_with_shutdown(listener, async move {
        stopped.await.ok();
    }));
    stop.send(()).expect("server is running");
    server.await.expect("joins").expect("serves and stops");
    assert!(probe.seen.slow_finished.load(Ordering::SeqCst));
    assert_eq!(
        ctx.jobs
            .jobs()
            .get(job.id)
            .await
            .expect("reads")
            .expect("exists")
            .state,
        JobState::Succeeded
    );
}

#[corlith_db::test]
async fn workers_do_not_start_when_the_settings_or_the_builder_say_so(db: Db) {
    let by_settings = AppBuilder::testing(db.clone())
        .jobs_workers(true)
        .settings(|settings| settings.jobs.workers = false)
        .build()
        .await
        .expect("builds");
    assert!(!by_settings.has_workers());
    drop(by_settings);
    let by_default = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    assert!(!by_default.has_workers(), "tests start workers themselves");
    drop(by_default);
    let started = AppBuilder::testing(db)
        .jobs_workers(true)
        .build()
        .await
        .expect("builds");
    assert!(started.has_workers());
}

/// Handlers of a type two modules declare, and a schedule of a type nobody handles, fail the
/// build and name the module.
#[corlith_db::test]
async fn bad_declarations_fail_the_build(db: Db) {
    struct Twice(&'static str);
    impl Module for Twice {
        fn name(&self) -> &'static str {
            self.0
        }
        fn version(&self) -> &'static str {
            "1.0.0"
        }
        fn register(&self, registrar: &mut Registrar) {
            registrar.job::<Work, _, _>(|_, _, _| async { Ok::<_, JobError>(()) });
        }
    }
    let error = AppBuilder::testing(db.clone())
        .module(Twice("one"))
        .module(Twice("two"))
        .build()
        .await
        .expect_err("two handlers for one type");
    assert!(error.to_string().contains("module `two`"), "{error}");

    struct Orphan;
    impl Module for Orphan {
        fn name(&self) -> &'static str {
            "orphan"
        }
        fn version(&self) -> &'static str {
            "1.0.0"
        }
        fn register(&self, registrar: &mut Registrar) {
            registrar.schedule(
                "orphan.tick",
                Every::interval(Duration::from_secs(60)).expect("an interval"),
                Tick {},
            );
        }
    }
    let error = AppBuilder::testing(db)
        .module(Orphan)
        .build()
        .await
        .expect_err("a schedule without a handler");
    assert!(error.to_string().contains("module `orphan`"), "{error}");
}

/// The plugin hook policy classifies every hook the jobs crate fires: refused, so plugins
/// cannot receive job lifecycle events (and cannot claim the namespaces).
#[corlith_db::test]
async fn job_hooks_are_classified_for_plugins(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let policy = app.context().plugins.hook_policy();
    let probe = corlith_core::Identifier::new("probe").expect("name");
    for hook in corlith_jobs::hooks::ALL {
        assert!(
            matches!(policy.classify(&probe, hook), Classification::Refused(_)),
            "{hook}"
        );
    }
    for namespace in ["job", "schedule"] {
        let id = corlith_core::Identifier::new(namespace).expect("name");
        assert!(
            !matches!(
                policy.classify(&id, &format!("{namespace}.anything")),
                Classification::Class(_)
            ),
            "`{namespace}.*` is reserved"
        );
    }
}
