//! Mail plugins send, and the work they do later: queued jobs and the schedules their manifests
//! declare (interface 0.3).
//!
//! [`MailJobsService`] says what the broker has checked before a call arrives and what an
//! implementation owes. Mail is [`crate::plugin_mail`]'s. A job reaches the plugin through
//! [`crate::Plugins::run_job`].
//!
//! * **One job type** ([`PluginJob`]) on the queue of sandboxed packages, enqueued by a producer
//!   minted for that one plugin: its quota (`[jobs.quotas]`) and its keys are its own, and the
//!   plugin's id in the job is the host's.
//! * **At least once, never twice at a time.** A job is leased to one worker; a plugin that
//!   answers an error, crashes or runs out of time has its job tried again later, up to its
//!   attempts, and then it is given up (`dead`), which an administrator sees and can retry. A
//!   plugin that no longer runs, or may have no jobs any more, has the job given up at once.
//! * **Keys** hold while the job waits for its first run: once it runs, what it works on may
//!   change behind it, so another with the same key is a new job.
//! * **Schedules** are looked at once a minute by a job of the kernel
//!   ([`RunSchedules`]), which reads what the running plugins declare then, whichever server it
//!   runs on. Each time a schedule is due it is queued once, however many servers there are;
//!   times missed while nothing ran are made up for by one run. A manifest's schedules are
//!   five minutes apart or minutes of a cron expression, so none runs more than once a minute.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_jobs::{Every, Job, JobContext, JobError, NewJob, Producer, Schedule};
use corlith_plugin::services::{JobOptions, Mail, ServiceError};
use corlith_plugin::{Capability, MailJobsService, ServiceResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::host::Site;
use crate::jobs::JobDeclarations;

/// The service behind `mail-send`, `job-enqueue` and `job-cancel`.
pub(crate) fn service(site: Site) -> Arc<dyn MailJobsService> {
    Arc::new(MailJobs { site })
}

/// The kernel's job types and schedules that carry out plugins' jobs.
pub(crate) fn declare(declarations: &mut JobDeclarations) {
    declarations.package_job::<PluginJob, _, _>(run);
    declarations.job::<RunSchedules, _, _>(|_, _, ctx: AppContext| async move {
        each_minute(&ctx).await.map_err(JobError::from)
    });
    if let Ok(minutely) = Every::interval(Duration::from_secs(60)) {
        declarations.schedule(RunSchedules::TYPE, minutely, RunSchedules::default());
    }
}

/// A job a plugin queued, or a schedule of it that is due.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginJob {
    pub plugin: Identifier,
    pub name: String,
    pub payload: Value,
    /// It was queued with a key.
    #[serde(default)]
    pub keyed: bool,
}

impl Job for PluginJob {
    const TYPE: &'static str = "plugin.job";

    /// Whose job it is, never what it is about.
    fn summary(&self) -> Value {
        json!({ "plugin": self.plugin, "name": self.name })
    }
}

/// Queue what plugins' schedules have due, end the roles plugins may not give any more
/// ([`crate::governance`]) and forget yesterday's salt ([`crate::plugin_visits`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunSchedules {}

impl Job for RunSchedules {
    const TYPE: &'static str = "kernel.plugin_schedules";
}

async fn run(
    job: PluginJob,
    context: JobContext,
    ctx: AppContext,
) -> std::result::Result<(), JobError> {
    if job.keyed && context.attempt() == 1 {
        context.release_unique_key().await?;
    }
    match ctx
        .plugins
        .run_job(&job.plugin, &job.name, &job.payload)
        .await
    {
        Ok(()) => Ok(()),
        Err(error @ (Error::NotFound(_) | Error::AccessDenied(_))) => {
            Err(JobError::permanent(error))
        }
        Err(error) => Err(JobError::retry(error)),
    }
}

struct MailJobs {
    site: Site,
}

/// What the jobs system refuses, as the plugin is told it.
fn refusal(error: Error) -> ServiceError {
    match &error {
        Error::Validation(errors) if !errors.get("producer").is_empty() => {
            ServiceError::limit("the plugin has too many unfinished jobs")
        }
        Error::Validation(errors) if !errors.get("payload").is_empty() => {
            ServiceError::too_large("the job payload is over the site's limit")
        }
        _ => error.into(),
    }
}

#[async_trait]
impl MailJobsService for MailJobs {
    async fn send(&self, plugin: &Identifier, mail: Mail) -> ServiceResult<String> {
        let ctx = self.site.context()?;
        crate::plugin_mail::send(&ctx, plugin, &mail).await
    }

    async fn enqueue(
        &self,
        plugin: &Identifier,
        name: &str,
        payload: Value,
        options: JobOptions,
    ) -> ServiceResult<String> {
        let ctx = self.site.context()?;
        let producer = ctx.jobs.package_producer(plugin)?;
        let job = PluginJob {
            plugin: plugin.clone(),
            name: name.to_owned(),
            payload,
            keyed: options.key.is_some(),
        };
        let mut new = NewJob::new(&producer, &job)?;
        if options.delay_secs > 0 {
            new = new.delay(Duration::from_secs(options.delay_secs));
        }
        if let Some(attempts) = options.max_attempts {
            new = new.max_attempts(attempts);
        }
        if let Some(key) = options.key {
            new = new.unique_key(key);
        }
        let queued = ctx.jobs.jobs().enqueue(new).await.map_err(refusal)?;
        Ok(queued.id.to_string())
    }

    async fn cancel(&self, plugin: &Identifier, key: &str) -> ServiceResult<bool> {
        let ctx = self.site.context()?;
        let producer = ctx.jobs.package_producer(plugin)?;
        let jobs = ctx.jobs.jobs();
        Ok(jobs.cancel_keyed::<PluginJob>(&producer, key).await?)
    }
}

/// The schedules of `plugin`'s manifest, as its producer's.
fn schedules_of(
    producer: &Producer,
    plugin: &Identifier,
    declared: &[corlith_plugin::declared::Schedule],
    zone: chrono_tz::Tz,
) -> Result<Vec<Schedule>> {
    declared
        .iter()
        .map(|schedule| {
            let every = match (schedule.every_secs(), &schedule.cron) {
                (Some(seconds), _) => Every::interval(Duration::from_secs(seconds))?,
                (None, Some(cron)) => Every::cron(cron, zone)?,
                (None, None) => return Err(Error::invalid("schedule", "names no time")),
            };
            let job = PluginJob {
                plugin: plugin.clone(),
                name: schedule.name.clone(),
                payload: Value::Null,
                keyed: false,
            };
            Schedule::new(producer, schedule.name.clone(), every, &job)
        })
        .collect()
}

/// What [`RunSchedules`] does. A failure of one duty keeps none of the others from its turn.
pub async fn each_minute(ctx: &AppContext) -> Result<()> {
    let settled = crate::governance::loans::settle(ctx).await;
    let forgotten = crate::plugin_visits::forget_past(ctx).await;
    run_schedules(ctx).await?;
    settled?;
    forgotten.map(drop)
}

/// Queue every schedule of a running plugin that is due. How many were.
pub async fn run_schedules(ctx: &AppContext) -> Result<usize> {
    let zone = crate::editorial::settings(ctx).await?.time_zone;
    let zone = chrono_tz::Tz::from_str(&zone).unwrap_or(chrono_tz::Tz::UTC);
    let mut due = 0;
    for plugin in ctx.plugins.list().await? {
        if !plugin.active
            || plugin.manifest.schedules.is_empty()
            || !plugin.granted.contains(&Capability::Jobs)
        {
            continue;
        }
        let producer = ctx.jobs.package_producer(&plugin.id)?;
        let schedules = schedules_of(&producer, &plugin.id, &plugin.manifest.schedules, zone);
        match schedules {
            Ok(schedules) => {
                for schedule in schedules {
                    match ctx.jobs.jobs().run_schedule(&schedule).await {
                        Ok(true) => due += 1,
                        Ok(false) => {}
                        Err(error) => tracing::error!(
                            %error, plugin = %plugin.id, schedule = %schedule.name(),
                            "running a plugin's schedule failed"
                        ),
                    }
                }
            }
            Err(error) => {
                tracing::error!(%error, plugin = %plugin.id, "a plugin's schedules are unusable");
            }
        }
    }
    Ok(due)
}

/// Whose schedules the jobs page shows, by the name of their row: `package:<id>/<name>` is the
/// plugin's, and runs while the plugin does and may have jobs.
pub async fn running_schedules(
    ctx: &AppContext,
) -> Result<std::collections::BTreeMap<String, Identifier>> {
    let mut running = std::collections::BTreeMap::new();
    for plugin in ctx.plugins.list().await? {
        if plugin.active && plugin.granted.contains(&Capability::Jobs) {
            for schedule in &plugin.manifest.schedules {
                running.insert(
                    format!("package:{}/{}", plugin.id, schedule.name),
                    plugin.id.clone(),
                );
            }
        }
    }
    Ok(running)
}
