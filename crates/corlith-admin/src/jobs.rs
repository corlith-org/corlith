//! `Admin/Jobs/Index`: the background job queue — counts per queue and state, a filterable
//! list (never a payload: each job shows its own redacted summary), the registered
//! schedules, and retry, cancel and purge, which are audited (`job.retry`, `job.cancel`,
//! `job.purge`). Gated by the restricted `jobs.administer`.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use chrono::{Duration, Utc};
use corlith_core::Error;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::{self, JOB_CANCEL, JOB_PURGE, JOB_RETRY};
use corlith_kernel::jobs::{CancelOutcome, JobFilter, JobState, Purge};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::json;

use crate::permissions::JOBS_ADMINISTER;
use crate::support::{Params, admin, done, offset, parse_id, text};
use crate::view::Paginated;

const INDEX: &str = "/admin/jobs";
/// Jobs per page.
pub const PAGE_SIZE: u32 = 50;
/// The longest age a purge may ask for, in hours (ten years).
const MAX_PURGE_HOURS: u64 = 24 * 365 * 10;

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
    let mut queues: Vec<String> = system.settings().queues.keys().cloned().collect();
    queues.extend(counts.iter().map(|count| count.queue.clone()));
    queues.sort();
    queues.dedup();
    let metrics = system.jobs().metrics().snapshot();
    inertia
        .render(
            "Admin/Jobs/Index",
            Props::new()
                .value("counts", counts)
                .value("queues", queues)
                .value("states", JobState::ALL)
                .value(
                    "jobs",
                    Paginated::new(jobs, total, u64::from(PAGE_SIZE), offset),
                )
                .value(
                    "filters",
                    json!({ "state": state, "queue": queue, "type": job_type }),
                )
                .value("schedules", system.schedules().await?)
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
    done(&inertia, &session, "The job will run again.", INDEX).await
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
        CancelOutcome::Cancelled => "The job was cancelled.",
        CancelOutcome::Requested => "The job is running; its worker was asked to stop it.",
        CancelOutcome::AlreadyFinished => "The job had already finished.",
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
        .ok_or_else(|| {
            Error::invalid(
                "state",
                "choose succeeded, dead or cancelled jobs to delete",
            )
        })?;
    if input.older_than_hours > MAX_PURGE_HOURS {
        return Err(Error::invalid("older_than_hours", "is too long").into());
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
        format!("Deleted {deleted} {state} job(s)."),
        INDEX,
    )
    .await
}
