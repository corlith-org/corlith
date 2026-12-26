//! `Admin/Jobs/Index`: the background job queue — counts per queue and state, a filterable
//! list (never a payload: each job shows its own redacted summary), the registered
//! schedules, and retry, cancel and purge, which are audited (`job.retry`, `job.cancel`,
//! `job.purge`), and the pauses of its queues (`job.queue.pause`, `job.queue.resume`).
//! `Admin/Jobs/Show`: one job and why its attempts failed. Gated by the restricted
//! `jobs.administer`.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use chrono::{Duration, Utc};
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::{self, JOB_CANCEL, JOB_PURGE, JOB_RETRY};
use corlith_kernel::jobs::{CancelOutcome, JobFilter, JobState, Purge};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permissions::JOBS_ADMINISTER;
use crate::support::{Params, admin, done, offset, parse_id, text};
use crate::view::Paginated;

const INDEX: &str = "/admin/jobs";
/// Jobs per page.
pub const PAGE_SIZE: u32 = 50;
/// The longest age a purge may ask for, in hours (ten years).
const MAX_PURGE_HOURS: u64 = 24 * 365 * 10;

/// The schedules, each with the package it belongs to (`null`: the site's own). A package's is
/// registered while the package runs and may have jobs: nothing else registers it.
async fn schedules(ctx: &AppContext) -> corlith_core::Result<Vec<Value>> {
    let mut running = corlith_kernel::plugin_mail_jobs::running_schedules(ctx).await?;
    let mut rows = Vec::new();
    for status in ctx.jobs.schedules().await? {
        let package = status
            .name
            .strip_prefix("package:")
            .and_then(|name| name.split_once('/'))
            .map(|(package, _)| package.to_owned());
        let registered = running.remove(&status.name).is_some() || status.registered;
        let mut row = json!(status);
        row["registered"] = registered.into();
        row["package"] = package.into();
        rows.push(row);
    }
    // Declared, and not looked at yet.
    for (name, package) in running {
        rows.push(json!({
            "name": name, "spec": "", "next_at": null, "last_fired_at": null,
            "registered": true, "package": package,
        }));
    }
    Ok(rows)
}

/// Each of `queues`: since when it is paused, and the types of job that wait while it is (none:
/// it cannot be paused).
async fn pauses(ctx: &AppContext, queues: &[String]) -> corlith_core::Result<Vec<Value>> {
    let jobs = ctx.jobs.jobs();
    let paused = jobs.paused().await?;
    Ok(queues
        .iter()
        .map(|queue| {
            let waits = if jobs.may_be_paused(queue) {
                jobs.held_in(queue)
            } else {
                Vec::new()
            };
            json!({
                "queue": queue,
                "paused_at": paused
                    .iter()
                    .find(|paused| paused.queue == *queue)
                    .map(|paused| paused.paused_at),
                "waits": waits,
            })
        })
        .collect())
}

/// The state named in a filter; anything else is no filter.
fn state_filter(value: &str) -> Option<JobState> {
    JobState::parse(value)
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let state = text(&params, "state");
    let queue = text(&params, "queue");
    let job_type = text(&params, "type");
    let offset = offset(&params);
    let system = &ctx.jobs;
    let filter = JobFilter {
        state: state_filter(&state),
        queue: (!queue.is_empty()).then(|| queue.clone()),
        job_type: (!job_type.is_empty()).then(|| job_type.clone()),
        producer: None,
        limit: PAGE_SIZE,
        offset: u32::try_from(offset).unwrap_or(u32::MAX),
    };
    let jobs = system.jobs().list(&filter).await?;
    let total = system.matching(&filter).await?;
    let counts = system.jobs().counts().await?;
    let queues = system.queue_names().await?;
    let pauses = pauses(&ctx, &queues).await?;
    let metrics = system.jobs().metrics().snapshot();
    inertia
        .render(
            "Admin/Jobs/Index",
            Props::new()
                .value("counts", counts)
                .value("queues", queues)
                .value("pauses", pauses)
                .value("states", JobState::ALL)
                .value(
                    "jobs",
                    Paginated::new(jobs, total, u64::from(PAGE_SIZE), offset),
                )
                .value(
                    "filters",
                    json!({ "state": state, "queue": queue, "type": job_type }),
                )
                .value("schedules", schedules(&ctx).await?)
                .value(
                    "metrics",
                    json!({
                        "succeeded": metrics.succeeded,
                        "retried": metrics.retried,
                        "dead": metrics.dead,
                        "recovered": metrics.recovered,
                        "schedules_fired": metrics.schedules_fired,
                    }),
                ),
        )
        .await
}

/// `GET /admin/jobs/{id}`: one job.
pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let id = parse_id(&id)?;
    let jobs = ctx.jobs.jobs();
    let info = jobs.get(id).await?.ok_or_else(|| Error::not_found("job"))?;
    let attempts = jobs.attempts(id).await?;
    let queue_paused = jobs
        .paused()
        .await?
        .iter()
        .any(|paused| paused.queue == info.queue);
    inertia
        .render(
            "Admin/Jobs/Show",
            Props::new()
                .value("job", &info)
                .value("attempts", attempts)
                .value("queue_paused", queue_paused)
                .value("can_retry", info.can_retry())
                .value("can_cancel", info.can_cancel()),
        )
        .await
}

/// `POST /admin/jobs/queues/{queue}/pause`: the gate decides who may, and asks for the step-up.
pub async fn pause(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(queue): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let message = if governance::operations::pause_queue(&ctx, &principal.actor(), &queue).await? {
        msg!("admin-jobs-queue-paused", queue = queue)
    } else {
        msg!("admin-jobs-queue-was-paused", queue = queue)
    };
    done(&inertia, &session, message, INDEX).await
}

/// `POST /admin/jobs/queues/{queue}/resume`.
pub async fn resume(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(queue): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let message = if governance::operations::resume_queue(&ctx, &principal.actor(), &queue).await? {
        msg!("admin-jobs-queue-resumed", queue = queue)
    } else {
        msg!("admin-jobs-queue-not-paused", queue = queue)
    };
    done(&inertia, &session, message, INDEX).await
}

pub async fn retry(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let id = parse_id(&id)?;
    let info = ctx
        .jobs
        .jobs()
        .get(id)
        .await?
        .ok_or_else(|| Error::not_found("job"))?;
    governance::run_job_action(
        &ctx,
        &principal.actor(),
        JOB_RETRY,
        &id.to_string(),
        json!({ "job_type": info.job_type, "queue": info.queue, "was": info.state }),
        || ctx.jobs.jobs().retry(id),
        |()| json!({}),
    )
    .await?;
    done(&inertia, &session, msg!("admin-jobs-retried"), INDEX).await
}

pub async fn cancel(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let id = parse_id(&id)?;
    let info = ctx
        .jobs
        .jobs()
        .get(id)
        .await?
        .ok_or_else(|| Error::not_found("job"))?;
    let outcome = governance::run_job_action(
        &ctx,
        &principal.actor(),
        JOB_CANCEL,
        &id.to_string(),
        json!({ "job_type": info.job_type, "queue": info.queue }),
        || ctx.jobs.jobs().cancel(id),
        |outcome| json!({ "outcome": outcome }),
    )
    .await?;
    let message = match outcome {
        CancelOutcome::Cancelled => msg!("admin-jobs-cancelled"),
        CancelOutcome::Requested => msg!("admin-jobs-cancel-requested"),
        CancelOutcome::AlreadyFinished => msg!("admin-jobs-already-finished"),
    };
    done(&inertia, &session, message, INDEX).await
}

/// `{ state, older_than_hours, queue? }`: delete finished jobs.
#[derive(Debug, Deserialize)]
pub struct PurgeInput {
    #[serde(default)]
    state: String,
    #[serde(default)]
    older_than_hours: u64,
    #[serde(default)]
    queue: String,
}

pub async fn purge(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, JOBS_ADMINISTER)?;
    let input: PurgeInput = input.parse()?;
    let state = JobState::parse(&input.state)
        .filter(|state| state.is_final())
        .ok_or_else(|| Error::invalid("state", msg!("admin-jobs-purge-state")))?;
    if input.older_than_hours > MAX_PURGE_HOURS {
        return Err(Error::invalid("older_than_hours", msg!("admin-is-too-long")).into());
    }
    let hours = i64::try_from(input.older_than_hours).unwrap_or(0);
    let queue = input.queue.trim().to_owned();
    let purge = Purge {
        state,
        finished_before: Utc::now() - Duration::hours(hours),
        queue: (!queue.is_empty()).then(|| queue.clone()),
    };
    let deleted = governance::run_job_action(
        &ctx,
        &principal.actor(),
        JOB_PURGE,
        state.as_str(),
        json!({ "state": state, "older_than_hours": input.older_than_hours, "queue": queue }),
        || ctx.jobs.jobs().purge(&purge),
        |deleted| json!({ "deleted": deleted }),
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-jobs-purged", count = deleted, state = state.as_str()),
        INDEX,
    )
    .await
}
