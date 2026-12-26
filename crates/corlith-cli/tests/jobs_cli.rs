//! `corlith jobs …` and `corlith cache clear`, driven through argument parsing and
//! [`corlith_cli::run`] against a real database: listing, retrying, cancelling and pruning
//! jobs (each change audited as the command-line operator), running a worker until told to
//! stop, and clearing the cache.

use std::path::Path;
use std::time::Duration;

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_kernel::jobs::{JobState, JobsPrune};
use uuid::Uuid;

fn environment(db: &Db, dir: &Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    settings.plugins.release_age.minimum_hours = 0;
    Environment {
        settings,
        db: Some(db.clone()),
        ..Environment::default()
    }
}

async fn exec(env: &Environment, args: &[&str]) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = Vec::new();
    let mut input = "".as_bytes();
    let result = corlith_cli::run(
        cli.command,
        env,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        &corlith_kernel::tools::OperatorKey::testing(),
    )
    .await;
    (result, String::from_utf8(out).expect("utf-8 output"))
}

async fn ok(env: &Environment, args: &[&str]) -> String {
    let (result, out) = exec(env, args).await;
    if let Err(error) = result {
        panic!("{args:?} failed: {error}\n{out}");
    }
    out
}

async fn enqueue_prune(env: &Environment) -> Uuid {
    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    // The kernel's producer is not reachable from the context; the testing feature enqueues
    // one of the kernel's own jobs as the kernel.
    ctx.jobs
        .enqueue_kernel_job(&JobsPrune {})
        .await
        .expect("enqueued")
        .id
}

async fn audited(env: &Environment, family: &str) -> Vec<corlith_kernel::governance::AuditEntry> {
    let setup = env.setup().await.expect("setup");
    corlith_kernel::governance::audit_log(
        setup.context(),
        &corlith_kernel::governance::AuditQuery {
            action: Some(family.into()),
            limit: 50,
            ..Default::default()
        },
    )
    .await
    .expect("log")
    .entries
}

#[test]
fn the_commands_parse_and_refuse_nonsense() {
    for args in [
        ["jobs", "work"].as_slice(),
        &[
            "jobs",
            "list",
            "--state",
            "dead",
            "--queue",
            "mail",
            "--type",
            "mail.send",
            "--limit",
            "5",
        ],
        &["jobs", "retry", "0190a000-0000-7000-8000-0000000000a1"],
        &["jobs", "cancel", "0190a000-0000-7000-8000-0000000000a1"],
        &["jobs", "prune"],
        &[
            "jobs",
            "prune",
            "--state",
            "dead",
            "--older-than-hours",
            "48",
            "--queue",
            "mail",
        ],
        &["cache", "clear"],
    ] {
        Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
            .unwrap_or_else(|error| panic!("{args:?}: {error}"));
    }
    for args in [
        ["jobs", "prune", "--older-than-hours", "2"].as_slice(),
        &["jobs", "prune", "--queue", "mail"],
        &["jobs", "retry"],
        &["jobs", "list", "--limit", "many"],
        &["cache"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied())).is_err(),
            "{args:?}"
        );
    }
}

#[corlith_db::test]
async fn list_cancel_retry_and_prune_jobs_as_the_operator(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    assert_eq!(ok(&env, &["jobs", "list"]).await.trim(), "No jobs.");
    let id = enqueue_prune(&env).await;
    let id_text = id.to_string();

    let listed = ok(&env, &["jobs", "list"]).await;
    assert!(listed.contains(&id_text), "{listed}");
    assert!(
        listed.contains("pending") && listed.contains("kernel.jobs_prune"),
        "{listed}"
    );
    assert!(
        ok(&env, &["jobs", "list", "--state", "dead"])
            .await
            .contains("No jobs."),
    );
    assert!(
        ok(&env, &["jobs", "list", "--type", "kernel.jobs_prune"])
            .await
            .contains(&id_text)
    );
    assert!(
        ok(&env, &["jobs", "list", "--queue", "mail"])
            .await
            .contains("No jobs.")
    );

    let cancelled = ok(&env, &["jobs", "cancel", &id_text]).await;
    assert!(cancelled.contains("Cancelled"), "{cancelled}");
    let retried = ok(&env, &["jobs", "retry", &id_text]).await;
    assert!(retried.contains("will run again"), "{retried}");
    // Retrying a job that is not dead or cancelled is a conflict.
    let (result, _) = exec(&env, &["jobs", "retry", &id_text]).await;
    assert!(
        matches!(result, Err(corlith_core::Error::Conflict(_))),
        "{result:?}"
    );

    // Bad input is an error, not a panic.
    for args in [
        ["jobs", "cancel", "nope"].as_slice(),
        &["jobs", "retry", "0190a000-0000-7000-8000-0000000000ff"],
        &["jobs", "list", "--state", "bogus"],
        &["jobs", "prune", "--state", "pending"],
    ] {
        assert!(exec(&env, args).await.0.is_err(), "{args:?}");
    }

    ok(&env, &["jobs", "cancel", &id_text]).await;
    let pruned = ok(&env, &["jobs", "prune", "--state", "cancelled"]).await;
    assert!(pruned.contains("Deleted 1 cancelled job(s)."), "{pruned}");
    assert!(ok(&env, &["jobs", "list"]).await.contains("No jobs."));
    let retention = ok(&env, &["jobs", "prune"]).await;
    assert!(
        retention.contains("Deleted 0 finished job(s) past their retention."),
        "{retention}"
    );

    // Every change is on the record, as the operator, from the command line: one record before
    // the operation (`attempted`) and one for its result.
    for (family, count) in [("job.cancel", 2), ("job.retry", 1), ("job.purge", 2)] {
        let records = audited(&env, family).await;
        let of = |phase: &str| {
            records
                .iter()
                .filter(|r| r.summary["phase"] == phase)
                .count()
        };
        assert_eq!(of("completed"), count, "{family}: {records:?}");
        // Every operation was attempted first; one that was refused is recorded as failed.
        assert_eq!(of("attempted"), of("completed") + of("failed"), "{family}");
        for record in &records {
            assert_eq!(record.actor_name, "operator");
            assert_eq!(record.source, "cli");
        }
    }
}

#[corlith_db::test]
async fn a_worker_runs_jobs_until_it_is_told_to_stop(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env = environment(&db, dir.path());
    env.settings.jobs.poll_interval_ms = 50;
    let id = enqueue_prune(&env).await;
    let watcher = env.setup().await.expect("setup");
    let cli = Cli::try_parse_from(["corlith", "jobs", "work"]).expect("parses");
    assert!(matches!(
        cli.command,
        corlith_cli::Command::Jobs(corlith_cli::JobsCommand::Work)
    ));
    let mut out = Vec::new();
    let mut input = "".as_bytes();
    let stop = async {
        for _ in 0..200 {
            let state = watcher
                .context()
                .jobs
                .jobs()
                .get(id)
                .await
                .expect("reads")
                .expect("exists")
                .state;
            if state == JobState::Succeeded {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the worker never ran the job");
    };
    corlith_cli::jobs::work(
        &env,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        stop,
    )
    .await
    .expect("works and stops");
    let out = String::from_utf8(out).expect("utf-8");
    assert!(
        out.contains(
            "serving backups (1), default (4), mail (2), mail_resets (4), notifications (2), \
             packages (2)"
        ),
        "{out}"
    );
    assert!(out.contains("module:kernel/kernel.jobs_prune"), "{out}");
    // (How many finished is not stated: the worker may already have reaped it.)
    assert!(
        out.contains("Worker stopped: ") && out.contains(", 0 handed back."),
        "{out}"
    );
}

#[corlith_db::test]
async fn clearing_the_cache_is_audited_as_the_operator(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    let out = ok(&env, &["cache", "clear"]).await;
    assert!(out.contains("Every cache was cleared."), "{out}");
    let records = audited(&env, "cache.clear").await;
    assert_eq!(records.len(), 2, "attempted, then completed");
    assert!(records.iter().any(|r| r.summary["phase"] == "attempted"));
    assert!(records.iter().any(|r| r.summary["phase"] == "completed"));
    assert_eq!(records[0].actor_name, "operator");
    assert_eq!(records[0].source, "cli");
}

/// `jobs show`, in words and as JSON.
#[corlith_db::test]
async fn one_job_is_shown(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    let id = enqueue_prune(&env).await.to_string();
    let shown = ok(&env, &["jobs", "show", &id]).await;
    for expected in [
        "Type: kernel.jobs_prune (queued by module:kernel)",
        "State: pending",
        "Queue: default, priority",
        &format!("Possible: corlith jobs cancel {id}"),
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
    let json = ok(&env, &["jobs", "show", &id, "--format", "json"]).await;
    let json: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(json["id"], id.as_str());
    assert_eq!(json["actions"], serde_json::json!(["cancel"]));
    assert_eq!(json["failed_attempts"], serde_json::json!([]));
    for other in ["0190a000-0000-7000-8000-0000000000ff", "nope"] {
        assert!(exec(&env, &["jobs", "show", other]).await.0.is_err());
    }
}

/// A pause holds only what may wait, is refused where nothing may, and is told by `doctor` and
/// `status`.
#[corlith_db::test]
async fn a_queue_is_paused_and_resumed_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = environment(&db, dir.path());
    let out = ok(&env, &["jobs", "pause", "default"]).await;
    // The guide says the same (docs/guide/self-hosting.md): a type joins this list only when
    // nothing that security or the law needs waits with it.
    assert_eq!(
        out.trim(),
        "The queue default is paused. These wait in it: media.derive, media.prepare, \
         paths.regenerate, search.rebuild. Everything else runs on."
    );
    let again = ok(&env, &["jobs", "pause", "default"]).await;
    assert!(again.contains("was paused already"), "{again}");
    let doctor = exec(&env, &["doctor"]).await.1;
    assert!(
        doctor.contains("the queue `default` is paused since"),
        "{doctor}"
    );
    let status = ok(&env, &["status"]).await;
    assert!(status.contains("paused: default"), "{status}");
    // What is not among them runs.
    let id = enqueue_prune(&env).await;
    let shown = ok(&env, &["jobs", "show", &id.to_string()]).await;
    assert!(shown.contains("Queue: default (paused)"), "{shown}");
    ok(&env, &["jobs", "run-due"]).await;
    let setup = env.setup().await.expect("setup");
    let job = setup.context().jobs.jobs().get(id).await.expect("reads");
    assert_eq!(job.expect("exists").state, JobState::Succeeded);

    for (queue, why) in [
        ("mail", "what must not wait"),
        ("mail_resets", "what must not wait"),
        ("notifications", "what must not wait"),
        ("elsewhere", "There is no queue"),
    ] {
        let (result, _) = exec(&env, &["jobs", "pause", queue]).await;
        let refused = result.expect_err("refused");
        assert!(matches!(refused, corlith_core::Error::Validation(_)));
        assert!(format!("{refused:?}").contains(why), "{queue}: {refused:?}");
    }
    let resumed = ok(&env, &["jobs", "resume", "default"]).await;
    assert!(resumed.contains("run again"), "{resumed}");
    let idle = ok(&env, &["jobs", "resume", "default"]).await;
    assert!(idle.contains("was not paused"), "{idle}");
    for family in ["job.queue.pause", "job.queue.resume"] {
        let records = audited(&env, family).await;
        assert_eq!(records.len(), 1, "{family}");
        assert_eq!(records[0].actor_name, "operator");
    }
}
