//! `jobs work|list|retry|cancel|prune`: the background job queue from the command line, and
//! `cache clear`. Commands are thin: the kernel's jobs system and cache do the work, and
//! every change is audited (as the command-line operator).

use std::future::Future;

use chrono::{Duration, Utc};
use corlith_core::{Error, Result};
use corlith_kernel::governance::{self, Actor, CACHE_CLEAR, JOB_CANCEL, JOB_PURGE, JOB_RETRY};
use corlith_kernel::jobs::{JobFilter, JobState, Purge};
use corlith_kernel::{AppContext, pages};
use serde_json::json;
use uuid::Uuid;

use crate::{CacheCommand, Environment, Io, JobsCommand};

pub async fn run(command: JobsCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    match command {
        JobsCommand::Work => work(env, io, crate::serve::shutdown_signal()).await,
        JobsCommand::List {
            state,
            queue,
            job_type,
            limit,
        } => {
            let setup = env.setup().await?;
            list(setup.context(), io, state, queue, job_type, limit).await
        }
        JobsCommand::Retry { id } => {
            let setup = env.setup().await?;
            let ctx = setup.context();
            let id = parse_id(&id)?;
            let info = ctx
                .jobs
                .jobs()
                .get(id)
                .await?
                .ok_or_else(|| Error::not_found("job"))?;
            governance::run_job_action(
                ctx,
                &Actor::operator(),
                JOB_RETRY,
                &id.to_string(),
                json!({ "job_type": info.job_type, "queue": info.queue, "was": info.state }),
                || ctx.jobs.jobs().retry(id),
                |()| json!({}),
            )
            .await?;
            io.line(format!("Job {id} will run again."))
        }
        JobsCommand::Cancel { id } => {
            let setup = env.setup().await?;
            let ctx = setup.context();
            let id = parse_id(&id)?;
            let info = ctx
                .jobs
                .jobs()
                .get(id)
                .await?
                .ok_or_else(|| Error::not_found("job"))?;
            let outcome = governance::run_job_action(
                ctx,
                &Actor::operator(),
                JOB_CANCEL,
                &id.to_string(),
                json!({ "job_type": info.job_type, "queue": info.queue }),
                || ctx.jobs.jobs().cancel(id),
                |outcome| json!({ "outcome": outcome }),
            )
            .await?;
            io.line(format!("Job {id}: {outcome:?}."))
        }
        JobsCommand::Prune {
            state,
            older_than_hours,
            queue,
        } => {
            let setup = env.setup().await?;
            prune(setup.context(), io, state, older_than_hours, queue).await
        }
    }
}

pub async fn cache(command: CacheCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    match command {
        CacheCommand::Clear => {
            let setup = env.setup().await?;
            let ctx = setup.context();
            governance::run_cache_action(
                ctx,
                &Actor::operator(),
                CACHE_CLEAR,
                "all",
                json!({ "scope": "every cache, on every instance" }),
                || pages::clear_all(&ctx.cache),
                |()| json!({}),
            )
            .await?;
            io.line("Every cache was cleared.")
        }
    }
}

fn parse_id(text: &str) -> Result<Uuid> {
    Uuid::parse_str(text.trim())
        .map_err(|_| Error::invalid("id", format!("`{text}` is not a job id")))
}

fn parse_state(text: &str) -> Result<JobState> {
    JobState::parse(text).ok_or_else(|| {
        Error::invalid(
            "state",
            format!("`{text}` is not a job state (pending, running, succeeded, dead, cancelled)"),
        )
    })
}

/// `jobs work`: run workers and the scheduler for the configured queues until `shutdown`
/// completes, then stop them gracefully (running jobs finish within the grace period, the
/// rest are handed back).
pub async fn work(
    env: &Environment,
    io: &mut Io<'_>,
    shutdown: impl Future<Output = ()>,
) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    let worker = ctx.jobs.start_worker()?;
    // Warnings and errors this process logs go to the events page.
    let drain = tokio::spawn(corlith_kernel::events::drain_loop(ctx.downgrade()));
    let queues: Vec<String> = ctx
        .jobs
        .settings()
        .queues
        .iter()
        .map(|(name, concurrency)| format!("{name} ({concurrency})"))
        .collect();
    io.line(format!(
        "Worker {} serving {}; schedules: {}",
        worker.id(),
        queues.join(", "),
        ctx.jobs.jobs().schedule_names().join(", ")
    ))?;
    shutdown.await;
    drain.abort();
    let report = worker.shutdown().await;
    io.line(format!(
        "Worker stopped: {} job(s) finished, {} handed back.",
        report.finished, report.released
    ))
}

async fn list(
    ctx: &AppContext,
    io: &mut Io<'_>,
    state: Option<String>,
    queue: Option<String>,
    job_type: Option<String>,
    limit: u32,
) -> Result<()> {
    let filter = JobFilter {
        state: state.as_deref().map(parse_state).transpose()?,
        queue,
        job_type,
        producer: None,
        limit,
        offset: 0,
    };
    let jobs = ctx.jobs.jobs().list(&filter).await?;
    if jobs.is_empty() {
        return io.line("No jobs.");
    }
    for job in jobs {
        io.line(format!(
            "{}  {:9}  {:8}  {}  attempt {}/{}  {}",
            job.id,
            job.state,
            job.queue,
            job.job_type,
            job.attempts,
            job.max_attempts,
            job.last_error.as_deref().unwrap_or("")
        ))?;
    }
    Ok(())
}

async fn prune(
    ctx: &AppContext,
    io: &mut Io<'_>,
    state: Option<String>,
    older_than_hours: u64,
    queue: Option<String>,
) -> Result<()> {
    let Some(state) = state else {
        let retention = corlith_kernel::jobs::retention_from(&ctx.settings.jobs);
        let pruned = governance::run_job_action(
            ctx,
            &Actor::operator(),
            JOB_PURGE,
            "retention",
            json!({}),
            || ctx.jobs.jobs().prune(&retention),
            |pruned| json!({ "deleted": pruned }),
        )
        .await?;
        return io.line(format!(
            "Deleted {pruned} finished job(s) past their retention."
        ));
    };
    let state = parse_state(&state)?;
    let hours = i64::try_from(older_than_hours)
        .map_err(|_| Error::invalid("older_than_hours", "is too long"))?;
    let purge = Purge {
        state,
        finished_before: Utc::now() - Duration::hours(hours),
        queue: queue.clone(),
    };
    let deleted = governance::run_job_action(
        ctx,
        &Actor::operator(),
        JOB_PURGE,
        state.as_str(),
        json!({ "state": state, "older_than_hours": older_than_hours, "queue": queue }),
        || ctx.jobs.jobs().purge(&purge),
        |deleted| json!({ "deleted": deleted }),
    )
    .await?;
    io.line(format!("Deleted {deleted} {state} job(s)."))
}
