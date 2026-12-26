//! `jobs work|retry|cancel|pause|resume|prune`: the background job queue from the command line
//! (`jobs list` and `jobs show` are tools: [`crate::tool`]). Commands are thin: the kernel's jobs system does the work, and
//! every change is audited (as the command-line operator).

use std::future::Future;

use chrono::{Duration, Utc};
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor, JOB_CANCEL, JOB_PURGE, JOB_RETRY};
use corlith_kernel::jobs::{JobState, Purge};
use serde_json::json;
use uuid::Uuid;

use crate::{Environment, Io, JobsCommand};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: JobsCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        JobsCommand::Work => work(env, io, crate::serve::shutdown_signal()).await,
        JobsCommand::Tool(_) => Err(Error::internal(
            "a tool command runs through the tool front",
        )),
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
                &Actor::operator(operator),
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
                &Actor::operator(operator),
                JOB_CANCEL,
                &id.to_string(),
                json!({ "job_type": info.job_type, "queue": info.queue }),
                || ctx.jobs.jobs().cancel(id),
                |outcome| json!({ "outcome": outcome }),
            )
            .await?;
            io.line(format!("Job {id}: {outcome:?}."))
        }
        JobsCommand::Pause { queue } => {
            let setup = env.setup().await?;
            let ctx = setup.context();
            let actor = Actor::operator(operator);
            if !governance::operations::pause_queue(ctx, &actor, &queue).await? {
                return io.line(format!("The queue {queue} was paused already."));
            }
            io.line(format!(
                "The queue {queue} is paused. These wait in it: {}. Everything else runs on.",
                ctx.jobs.jobs().held_in(&queue).join(", ")
            ))
        }
        JobsCommand::Resume { queue } => {
            let setup = env.setup().await?;
            let actor = Actor::operator(operator);
            if governance::operations::resume_queue(setup.context(), &actor, &queue).await? {
                io.line(format!("The jobs of the queue {queue} run again."))
            } else {
                io.line(format!("The queue {queue} was not paused."))
            }
        }
        JobsCommand::Prune {
            state,
            older_than_hours,
            queue,
        } => {
            let setup = env.setup().await?;
            prune(
                setup.context(),
                io,
                state,
                older_than_hours,
                queue,
                operator,
            )
            .await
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

async fn prune(
    ctx: &AppContext,
    io: &mut Io<'_>,
    state: Option<String>,
    older_than_hours: u64,
    queue: Option<String>,
    operator: &OperatorKey,
) -> Result<()> {
    let Some(state) = state else {
        let retention = corlith_kernel::jobs::retention_from(&ctx.settings.jobs);
        let pruned = governance::run_job_action(
            ctx,
            &Actor::operator(operator),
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
        &Actor::operator(operator),
        JOB_PURGE,
        state.as_str(),
        json!({ "state": state, "older_than_hours": older_than_hours, "queue": queue }),
        || ctx.jobs.jobs().purge(&purge),
        |deleted| json!({ "deleted": deleted }),
    )
    .await?;
    io.line(format!("Deleted {deleted} {state} job(s)."))
}
